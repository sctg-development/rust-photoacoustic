// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Filter node implementation and channel targeting
//!
//! This module provides filtering capabilities for audio signals, supporting
//! both single and dual-channel processing with flexible channel targeting.

use super::data::ProcessingData;
use super::traits::ProcessingNode;
use crate::preprocessing::Filter;
use anyhow::Result;
use log;

/// Filter node that applies a digital filter to audio channels
///
/// The filter node applies digital signal processing filters to either individual
/// channels or both channels of audio data. It supports both single and dual-channel
/// input data.
///
/// ### Supported Operations
///
/// - Apply filter to Channel A only
/// - Apply filter to Channel B only  
/// - Apply filter to both channels
/// - Process single-channel data
///
/// ### Examples
///
/// Using with a bandpass filter:
///
/// ```no_run
/// use rust_photoacoustic::processing::{FilterNode, ChannelTarget, ProcessingNode, ProcessingData};
/// use rust_photoacoustic::preprocessing::BandpassFilter;
///
/// // Create a bandpass filter for both channels (2nd order = 12dB/octave)
/// let filter = Box::new(BandpassFilter::new(1000.0, 100.0).with_order(2)); // 1kHz center, 100Hz bandwidth
/// let mut filter_node = FilterNode::new(
///     "bandpass".to_string(),
///     filter,
///     ChannelTarget::Both
/// );
///
/// let input = ProcessingData::DualChannel {
///     channel_a: vec![0.1, 0.5, 0.3, 0.8],
///     channel_b: vec![0.2, 0.4, 0.6, 0.9],
///     sample_rate: 44100,
///     timestamp: 1000,
///     frame_number: 1,
/// };
///
/// let result = filter_node.process(input)?;
/// match result {
///     ProcessingData::DualChannel { channel_a, channel_b, .. } => {
///         // Both channels have been filtered
///         assert_eq!(channel_a.len(), 4);
///         assert_eq!(channel_b.len(), 4);
///     }
///     _ => panic!("Expected DualChannel output"),
/// }
/// Ok::<(), anyhow::Error>(())
/// ```
///
/// Channel-specific filtering:
///
/// ```no_run
/// use rust_photoacoustic::processing::{FilterNode, ChannelTarget, ProcessingNode};
/// use rust_photoacoustic::preprocessing::BandpassFilter;
///
/// // Create a bandpass filter for channel A only (4th order = 24dB/octave)
/// let filter = Box::new(BandpassFilter::new(2000.0, 200.0).with_order(4)); // 2kHz center, 200Hz bandwidth
/// let filter_node = FilterNode::new(
///     "bandpass_a".to_string(),
///     filter,
///     ChannelTarget::ChannelA
/// );
///
/// assert_eq!(filter_node.node_type(), "filter");
/// ```
pub struct FilterNode {
    id: String,
    /// One filter for each channel, with the same settings. A filter remembers the signal it has
    /// seen: a single one applied to both channels mixed them, which reduced the difference A-B.
    filters: [Box<dyn Filter>; 2],
    target_channel: ChannelTarget,
    /// Sampling frequency of the last frame, 0 before the first one.
    sample_rate: u32,
}

/// Channel targeting options for filter and other dual-channel operations
///
/// Specifies which channel(s) should be affected by processing operations
/// that can target individual channels.
///
/// ### Variants
///
/// - [`ChannelA`](ChannelTarget::ChannelA) - Target only the first audio channel
/// - [`ChannelB`](ChannelTarget::ChannelB) - Target only the second audio channel
/// - [`Both`](ChannelTarget::Both) - Target both audio channels
///
/// ### Examples
///
/// ```no_run
/// use rust_photoacoustic::processing::ChannelTarget;
///
/// // Select different channels
/// let target_a = ChannelTarget::ChannelA;
/// let target_b = ChannelTarget::ChannelB;
/// let target_both = ChannelTarget::Both;
///
/// // Use in match expressions
/// match target_a {
///     ChannelTarget::ChannelA => println!("Processing channel A"),
///     ChannelTarget::ChannelB => println!("Processing channel B"),
///     ChannelTarget::Both => println!("Processing both channels"),
/// }
/// ```
#[derive(Debug, Clone)]
pub enum ChannelTarget {
    ChannelA,
    ChannelB,
    Both,
}

impl FilterNode {
    /// Create a new filter node
    ///
    /// ### Arguments
    ///
    /// * `id` - Unique identifier for this node
    /// * `filter` - The digital filter to apply (must implement [`Filter`] trait)
    /// * `target_channel` - Which channel(s) to apply the filter to
    ///
    /// ### Examples
    ///
    /// ```no_run
    /// use rust_photoacoustic::processing::{FilterNode, ChannelTarget};
    /// use rust_photoacoustic::preprocessing::BandpassFilter;
    ///
    /// // Create a 4th-order bandpass filter (the order must be even)
    /// let filter = Box::new(BandpassFilter::new(1000.0, 100.0).with_order(4)); // 1kHz center, 100Hz bandwidth
    /// let filter_node = FilterNode::new(
    ///     "bandpass_filter".to_string(),
    ///     filter,
    ///     ChannelTarget::Both
    /// );
    /// ```
    pub fn new(id: String, filter: Box<dyn Filter>, target_channel: ChannelTarget) -> Self {
        let filters = [filter.fresh_copy(), filter];
        Self {
            id,
            filters,
            target_channel,
            sample_rate: 0,
        }
    }

    /// Adjust the filters to the sampling frequency of the signal.
    ///
    /// The frame knows it for certain, the configuration only states an intention: a sound card
    /// can open at another frequency. With a filter computed for 48 kHz, a signal sampled at
    /// 44.1 kHz was filtered 8 % too low, outside the peak of the cell.
    fn follow_sample_rate(&mut self, sample_rate: u32) -> Result<()> {
        if sample_rate != self.sample_rate {
            let parameters = serde_json::json!({ "sample_rate": sample_rate });
            for filter in &mut self.filters {
                filter.update_config(&parameters)?;
            }
            self.sample_rate = sample_rate;
        }
        Ok(())
    }
}

impl ProcessingNode for FilterNode {
    fn process(&mut self, input: ProcessingData) -> Result<ProcessingData> {
        match input {
            ProcessingData::DualChannel {
                mut channel_a,
                mut channel_b,
                sample_rate,
                timestamp,
                frame_number,
            } => {
                self.follow_sample_rate(sample_rate)?;
                let [filter_a, filter_b] = &self.filters;
                match self.target_channel {
                    ChannelTarget::ChannelA => {
                        channel_a = filter_a.apply(&channel_a);
                    }
                    ChannelTarget::ChannelB => {
                        channel_b = filter_b.apply(&channel_b);
                    }
                    ChannelTarget::Both => {
                        channel_a = filter_a.apply(&channel_a);
                        channel_b = filter_b.apply(&channel_b);
                    }
                }

                Ok(ProcessingData::DualChannel {
                    channel_a,
                    channel_b,
                    sample_rate,
                    timestamp,
                    frame_number,
                })
            }
            ProcessingData::SingleChannel {
                samples,
                sample_rate,
                timestamp,
                frame_number,
            } => {
                self.follow_sample_rate(sample_rate)?;
                let filtered_samples = self.filters[0].apply(&samples);
                Ok(ProcessingData::SingleChannel {
                    samples: filtered_samples,
                    sample_rate,
                    timestamp,
                    frame_number,
                })
            }
            _ => anyhow::bail!("FilterNode can only process DualChannel or SingleChannel data"),
        }
    }

    fn node_id(&self) -> &str {
        &self.id
    }

    fn node_type(&self) -> &str {
        "filter"
    }

    fn accepts_input(&self, input: &ProcessingData) -> bool {
        matches!(
            input,
            ProcessingData::DualChannel { .. } | ProcessingData::SingleChannel { .. }
        )
    }

    fn output_type(&self, input: &ProcessingData) -> Option<String> {
        match input {
            ProcessingData::DualChannel { .. } => Some("DualChannel".to_string()),
            ProcessingData::SingleChannel { .. } => Some("SingleChannel".to_string()),
            _ => None,
        }
    }

    fn reset(&mut self) {
        self.filters = self.filters.each_ref().map(|filter| filter.fresh_copy());
    }

    fn clone_node(&self) -> Box<dyn ProcessingNode> {
        // The settings are copied, not the memory: the copy may follow another signal.
        Box::new(Self {
            id: self.id.clone(),
            filters: self.filters.each_ref().map(|filter| filter.fresh_copy()),
            target_channel: self.target_channel.clone(),
            sample_rate: self.sample_rate,
        })
    }

    fn supports_hot_reload(&self) -> bool {
        true // FilterNode supports hot-reload for target_channel parameter
    }

    fn update_config(&mut self, parameters: &serde_json::Value) -> anyhow::Result<bool> {
        let mut updated = false;

        // Update target channel if provided
        if let Some(target) = parameters.get("target_channel") {
            if let Some(target_str) = target.as_str() {
                match target_str {
                    "channel_a" | "ChannelA" => {
                        self.target_channel = ChannelTarget::ChannelA;
                        updated = true;
                    }
                    "channel_b" | "ChannelB" => {
                        self.target_channel = ChannelTarget::ChannelB;
                        updated = true;
                    }
                    "both" | "Both" => {
                        self.target_channel = ChannelTarget::Both;
                        updated = true;
                    }
                    _ => {
                        anyhow::bail!("Invalid target_channel value. Must be 'channel_a', 'channel_b', or 'both'");
                    }
                }
            } else {
                anyhow::bail!("target_channel must be a string");
            }
        }

        // Update the underlying filter's parameters if provided
        // Extract filter-specific parameters from the main parameters object
        let mut filter_params = serde_json::Map::new();

        // `sample_rate` is not forwarded: the signal itself imposes it, see
        // `follow_sample_rate`. A wrong value in the file would move the band.
        if let Some(order) = parameters.get("order") {
            filter_params.insert("order".to_string(), order.clone());
        }

        // The configuration file and the filters do not use the same names. Both are accepted:
        // with the short ones only, a change of `center_frequency` was silently ignored.
        let center = parameters
            .get("center_frequency")
            .or_else(|| parameters.get("center_freq"));
        let bandwidth = parameters.get("bandwidth");

        // BandpassFilter specific parameters
        if let Some(center_freq) = center {
            filter_params.insert("center_freq".to_string(), center_freq.clone());
        }
        if let Some(bandwidth) = bandwidth {
            filter_params.insert("bandwidth".to_string(), bandwidth.clone());
        }
        // The Butterworth band-pass filter is defined by its two edges, computed as in the
        // creation of the graph. The other filters ignore them.
        if let (Some(center), Some(width)) = (
            center.and_then(|v| v.as_f64()),
            bandwidth.and_then(|v| v.as_f64()),
        ) {
            if width <= 0.0 || center <= width / 2.0 {
                anyhow::bail!("Invalid band: center {center} Hz, bandwidth {width} Hz");
            }
            filter_params.insert("low_freq".to_string(), (center - width / 2.0).into());
            filter_params.insert("high_freq".to_string(), (center + width / 2.0).into());
        }

        // LowpassFilter and HighpassFilter specific parameters
        if let Some(cutoff_freq) = parameters
            .get("cutoff_frequency")
            .or_else(|| parameters.get("cutoff_freq"))
        {
            filter_params.insert("cutoff_freq".to_string(), cutoff_freq.clone());
        }

        // If we have filter parameters to update, try to update the underlying filter
        if !filter_params.is_empty() {
            let filter_value = serde_json::Value::Object(filter_params);
            let [filter_a, filter_b] = &mut self.filters;
            // Both have the same settings: if the first accepts the values, so does the second.
            let result = filter_a
                .update_config(&filter_value)
                .and_then(|_| filter_b.update_config(&filter_value));
            match result {
                Ok(filter_updated) => {
                    if filter_updated {
                        updated = true;
                    }
                }
                Err(e) => {
                    // Log the error but don't fail the entire update if only filter update failed
                    log::warn!("Failed to update underlying filter configuration: {}", e);
                    // Re-throw the error to inform the caller
                    anyhow::bail!("Filter configuration update failed: {}", e);
                }
            }
        }

        Ok(updated)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preprocessing::filter::{BandpassFilter, LowpassFilter};
    use crate::processing::nodes::data::ProcessingData;
    use serde_json::json;

    #[test]
    fn test_filter_node_creation() {
        let filter = Box::new(LowpassFilter::new(1000.0));
        let node = FilterNode::new("test".to_string(), filter, ChannelTarget::Both);

        assert_eq!(node.node_id(), "test");
        assert_eq!(node.node_type(), "filter");
    }

    /// Level of a 2 kHz tone at the output of a node, relative to its input.
    fn tone_level(node: &mut FilterNode) -> f32 {
        let tone: Vec<f32> = (0..9600)
            .map(|i| (i as f32 * std::f32::consts::TAU * 2000.0 / 48_000.0).sin())
            .collect();
        let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        let input = ProcessingData::SingleChannel {
            samples: tone.clone(),
            sample_rate: 48_000,
            timestamp: 0,
            frame_number: 0,
        };
        match node.process(input).unwrap() {
            // The first half is left out: the filter is settling.
            ProcessingData::SingleChannel { samples, .. } => rms(&samples[4800..]) / rms(&tone),
            other => panic!("unexpected output {other:?}"),
        }
    }

    /// With the names of the configuration file, the filter really moves: the tone passes only
    /// when the filter is on it. Checking the returned value would not be enough: it was already
    /// `true` when the frequency was ignored.
    #[test]
    fn update_config_accepts_the_names_of_the_configuration_file() {
        use crate::preprocessing::filter::ButterBandpassFilter;
        let band =
            |center: f64| json!({"center_frequency": center, "bandwidth": 200.0, "order": 4});
        let filters: [Box<dyn Filter>; 2] = [
            Box::new(BandpassFilter::new(8000.0, 200.0).with_sample_rate(48_000)),
            Box::new(ButterBandpassFilter::new(7900.0, 8100.0, 48_000.0, 4)),
        ];
        for filter in filters {
            let mut node = FilterNode::new("f".into(), filter, ChannelTarget::Both);
            assert!(tone_level(&mut node) < 0.1);
            assert!(node.update_config(&band(2000.0)).unwrap());
            assert!(tone_level(&mut node) > 0.5);
            assert!(node.update_config(&band(8000.0)).unwrap());
            assert!(tone_level(&mut node) < 0.1);
            // A band that starts below 0 Hz is refused, and the filter is unchanged.
            assert!(node.update_config(&band(50.0)).is_err());
            assert!(tone_level(&mut node) < 0.1);
        }
        let low = Box::new(LowpassFilter::new(100.0).with_sample_rate(48_000));
        let mut node = FilterNode::new("f".into(), low, ChannelTarget::Both);
        assert!(tone_level(&mut node) < 0.1);
        node.update_config(&json!({"cutoff_frequency": 10_000.0}))
            .unwrap();
        assert!(tone_level(&mut node) > 0.5);
    }

    #[test]
    fn test_filter_node_update_config_target_channel() {
        let filter = Box::new(LowpassFilter::new(1000.0));
        let mut node = FilterNode::new("test".to_string(), filter, ChannelTarget::Both);

        // Update to channel A
        let params = json!({"target_channel": "channel_a"});
        let result = node.update_config(&params);

        assert!(result.is_ok());
        assert!(result.unwrap());
        assert!(matches!(node.target_channel, ChannelTarget::ChannelA));

        // Update to channel B
        let params = json!({"target_channel": "channel_b"});
        let result = node.update_config(&params);

        assert!(result.is_ok());
        assert!(result.unwrap());
        assert!(matches!(node.target_channel, ChannelTarget::ChannelB));

        // Update to both
        let params = json!({"target_channel": "both"});
        let result = node.update_config(&params);

        assert!(result.is_ok());
        assert!(result.unwrap());
        assert!(matches!(node.target_channel, ChannelTarget::Both));
    }

    #[test]
    fn test_filter_node_update_config_target_channel_case_insensitive() {
        let filter = Box::new(LowpassFilter::new(1000.0));
        let mut node = FilterNode::new("test".to_string(), filter, ChannelTarget::Both);

        // Test uppercase variants
        let params = json!({"target_channel": "ChannelA"});
        let result = node.update_config(&params);

        assert!(result.is_ok());
        assert!(result.unwrap());
        assert!(matches!(node.target_channel, ChannelTarget::ChannelA));

        let params = json!({"target_channel": "ChannelB"});
        let result = node.update_config(&params);

        assert!(result.is_ok());
        assert!(result.unwrap());
        assert!(matches!(node.target_channel, ChannelTarget::ChannelB));

        let params = json!({"target_channel": "Both"});
        let result = node.update_config(&params);

        assert!(result.is_ok());
        assert!(result.unwrap());
        assert!(matches!(node.target_channel, ChannelTarget::Both));
    }

    #[test]
    fn test_filter_node_update_config_invalid_target_channel() {
        let filter = Box::new(LowpassFilter::new(1000.0));
        let mut node = FilterNode::new("test".to_string(), filter, ChannelTarget::Both);

        let params = json!({"target_channel": "invalid"});
        let result = node.update_config(&params);

        assert!(result.is_err());
    }

    #[test]
    fn test_filter_node_update_config_no_params() {
        let filter = Box::new(LowpassFilter::new(1000.0));
        let mut node = FilterNode::new("test".to_string(), filter, ChannelTarget::Both);

        let params = json!({});
        let result = node.update_config(&params);

        assert!(result.is_ok());
        assert!(!result.unwrap()); // Should return false for no updates
    }

    /// Two channels carrying different tones, as many samples as a real frame.
    fn two_tones(sample_rate: u32) -> ProcessingData {
        let tone = |freq: f32| -> Vec<f32> {
            (0..sample_rate)
                .map(|i| (i as f32 * std::f32::consts::TAU * freq / sample_rate as f32).sin())
                .collect()
        };
        ProcessingData::DualChannel {
            channel_a: tone(2000.0),
            channel_b: vec![0.0; sample_rate as usize],
            sample_rate,
            timestamp: 0,
            frame_number: 0,
        }
    }

    /// The silent channel must stay silent: the shared filter copied the end of A into B.
    #[test]
    fn the_channels_do_not_mix() {
        let filter = Box::new(BandpassFilter::new(2000.0, 100.0).with_order(4));
        let mut node = FilterNode::new("f".to_string(), filter, ChannelTarget::Both);
        match node.process(two_tones(48_000)).unwrap() {
            ProcessingData::DualChannel { channel_b, .. } => {
                assert!(channel_b.iter().all(|y| *y == 0.0));
            }
            other => panic!("unexpected output {other:?}"),
        }
    }

    /// The band stays in place whatever the frequency of the sound card.
    #[test]
    fn the_band_follows_the_sample_rate_of_the_signal() {
        for sample_rate in [44_100, 48_000, 96_000] {
            let filter = Box::new(BandpassFilter::new(2000.0, 100.0).with_order(4));
            let mut node = FilterNode::new("f".to_string(), filter, ChannelTarget::Both);
            match node.process(two_tones(sample_rate)).unwrap() {
                ProcessingData::DualChannel { channel_a, .. } => {
                    let end = &channel_a[channel_a.len() / 2..];
                    let peak = end.iter().fold(0.0_f32, |max, y| max.max(y.abs()));
                    assert!((peak - 1.0).abs() < 0.02, "{sample_rate} Hz: {peak}");
                }
                other => panic!("unexpected output {other:?}"),
            }
        }
    }
}

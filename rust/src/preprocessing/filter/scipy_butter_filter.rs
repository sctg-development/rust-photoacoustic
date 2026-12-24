// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Butterworth digital filters designed like SciPy, as second-order sections
//!
//! The coefficients are those of `scipy.signal.butter(..., output="sos")`. They are applied like
//! `scipy.signal.sosfilt` with its memory: the filter goes on from one frame to the next.
//!
//! The former versions used `sosfiltfilt`, which filters each frame forward then backward. It
//! cancels the delay, but it needs the whole signal: applied to separate frames, it started again
//! at both ends of each one and its gain depended on `frame_size`. Three consequences for a
//! configuration written for these versions:
//!
//! - the attenuation is the one of the requested order, no longer twice as much: -3 dB at the
//!   edges of the band instead of -6 dB;
//! - the signal is delayed. Both channels are delayed by the same amount and the phase of a
//!   lock-in shifts by a constant, its amplitude does not change;
//! - the first frames after the start are weaker, while the filter settles.
//!
//! # Examples
//!
//! ```no_run
//! use rust_photoacoustic::preprocessing::filter::{Filter, scipy_butter_filter::ButterBandpassFilter};
//!
//! // Create a 4th-order Butterworth bandpass filter (20-20000 Hz) at 48kHz sample rate
//! let filter = ButterBandpassFilter::new(20.0, 20000.0, 48000.0, 4);
//! let input = vec![1.0, 0.5, -0.3, 0.8, -0.2];
//! let output = filter.apply(&input);
//! ```

use super::sections::{Section, SectionCascade};
use super::Filter;
use anyhow::Result;
use sci_rs::signal::filter::design::{
    iirfilter_dyn, DigitalFilter, FilterBandType, FilterOutputType, FilterType,
};
use serde_json::Value;
use std::sync::Mutex;

/// Design a Butterworth filter.
///
/// ### Parameters
///
/// * `band` - Shape of the filter
/// * `order` - Order of the low-pass prototype; a band-pass has two poles for each
/// * `frequencies` - Cutoff frequency, or both edges of the band, in Hz
/// * `sample_rate` - Sampling frequency in Hz
///
/// ### Errors
///
/// The frequencies must be increasing, above 0 and below half the sampling frequency. The design
/// routine does not check them and would return coefficients that amplify without limit.
pub(super) fn design_butterworth(
    band: FilterBandType,
    order: usize,
    frequencies: &[f64],
    sample_rate: f64,
) -> Result<SectionCascade> {
    let nyquist = sample_rate / 2.0;
    let increasing = frequencies.windows(2).all(|pair| pair[0] < pair[1]);
    let inside = frequencies.iter().all(|f| *f > 0.0 && *f < nyquist);
    if order == 0 || !increasing || !inside {
        anyhow::bail!(
            "Butterworth filter impossible: order {order}, {frequencies:?} Hz, sampling at \
             {sample_rate} Hz"
        );
    }

    // SciPy counts the frequencies in fractions of half the sampling frequency.
    let normalized = frequencies.iter().map(|f| f / nyquist).collect();
    let filter = iirfilter_dyn(
        order,
        normalized,
        None, // Ripple in the band: none for Butterworth
        None, // Attenuation out of the band: given by the order
        Some(band),
        Some(FilterType::Butterworth),
        Some(false), // Digital, not analog
        Some(FilterOutputType::Sos),
        None, // Sampling frequency: already normalized
    );
    let DigitalFilter::Sos(design) = filter else {
        anyhow::bail!("The design routine did not return second-order sections");
    };
    let sections = design.sos.iter().map(|sos| Section {
        b: sos.b.map(|value| value / sos.a[0]),
        a: [sos.a[1] / sos.a[0], sos.a[2] / sos.a[0]],
    });
    Ok(SectionCascade::new(sections.collect()))
}

/// Filter the next samples, after computing the sections if a parameter has changed.
///
/// An impossible filter gives silence. Letting the raw signal through would be taken for a
/// measurement, with the noise of the whole spectrum counted as gas.
pub(super) fn apply_cascade(
    cascade: &Mutex<Option<SectionCascade>>,
    design: impl FnOnce() -> Result<SectionCascade>,
    signal: &[f32],
) -> Vec<f32> {
    let mut cascade = cascade.lock().unwrap();
    if cascade.is_none() {
        match design() {
            Ok(new) => *cascade = Some(new),
            Err(error) => {
                log::error!("{error}");
                return vec![0.0; signal.len()];
            }
        }
    }
    match cascade.as_ref() {
        Some(ready) => ready.apply(signal),
        None => vec![0.0; signal.len()],
    }
}

/// Butterworth bandpass filter
///
/// Implements a Butterworth bandpass filter using SciPy's approach:
/// - SOS (Second-Order Sections) representation for numerical stability
/// - Continuous from one frame to the next
///
/// # Parameters
/// - `low_freq`: Lower cutoff frequency in Hz
/// - `high_freq`: Upper cutoff frequency in Hz  
/// - `sample_rate`: Sample rate in Hz
/// - `order`: Filter order (higher = steeper roll-off)
#[derive(Debug)]
pub struct ButterBandpassFilter {
    low_freq: f64,
    high_freq: f64,
    sample_rate: f64,
    order: usize,
    /// Computed at the first use after a change of parameter.
    cascade: Mutex<Option<SectionCascade>>,
}

impl ButterBandpassFilter {
    /// Create a new Butterworth bandpass filter
    ///
    /// # Arguments
    /// * `low_freq` - Lower cutoff frequency in Hz
    /// * `high_freq` - Upper cutoff frequency in Hz
    /// * `sample_rate` - Sample rate in Hz
    /// * `order` - Filter order (typically 2, 4, 6, 8)
    ///
    /// # Examples
    /// ```no_run
    /// use rust_photoacoustic::preprocessing::filter::scipy_butter_filter::ButterBandpassFilter;
    ///
    /// // 4th-order bandpass filter from 20 Hz to 20 kHz at 48 kHz sample rate
    /// let filter = ButterBandpassFilter::new(20.0, 20000.0, 48000.0, 4);
    /// ```
    pub fn new(low_freq: f64, high_freq: f64, sample_rate: f64, order: usize) -> Self {
        Self {
            low_freq,
            high_freq,
            sample_rate,
            order,
            cascade: Mutex::new(None),
        }
    }

    /// Create a new Butterworth bandpass filter with default sample rate
    ///
    /// # Arguments
    /// * `low_freq` - Lower cutoff frequency in Hz
    /// * `high_freq` - Upper cutoff frequency in Hz
    ///
    /// # Examples
    /// ```no_run
    /// use rust_photoacoustic::preprocessing::filter::scipy_butter_filter::ButterBandpassFilter;
    ///
    /// // Create filter that will be configured later with sample rate and order
    /// let filter = ButterBandpassFilter::new_builder(20.0, 20000.0)
    ///     .with_sample_rate(48000.0)
    ///     .with_order(4);
    /// ```
    pub fn new_builder(low_freq: f64, high_freq: f64) -> Self {
        Self {
            low_freq,
            high_freq,
            sample_rate: 48000.0, // Default sample rate
            order: 4,             // Default order
            cascade: Mutex::new(None),
        }
    }

    /// Set the sample rate for the filter (builder pattern)
    pub fn with_sample_rate(mut self, sample_rate: f64) -> Self {
        self.sample_rate = sample_rate;
        self
    }

    /// Set the filter order (builder pattern)
    pub fn with_order(mut self, order: usize) -> Self {
        self.order = order;
        self
    }

    /// Get or compute the SOS coefficients
    /// Compute the sections of the filter.
    fn design(&self) -> Result<SectionCascade> {
        design_butterworth(
            FilterBandType::Bandpass,
            self.order,
            &[self.low_freq, self.high_freq],
            self.sample_rate,
        )
    }
}

impl Filter for ButterBandpassFilter {
    fn apply(&self, signal: &[f32]) -> Vec<f32> {
        apply_cascade(&self.cascade, || self.design(), signal)
    }

    fn fresh_copy(&self) -> Box<dyn Filter> {
        Box::new(Self::new(
            self.low_freq,
            self.high_freq,
            self.sample_rate,
            self.order,
        ))
    }

    fn update_config(&mut self, parameters: &Value) -> Result<bool> {
        let mut updated = false;

        if let Some(new_low_freq) = parameters.get("low_freq").and_then(|v| v.as_f64()) {
            if new_low_freq > 0.0 && new_low_freq < self.sample_rate / 2.0 {
                self.low_freq = new_low_freq;
                updated = true;
            }
        }

        if let Some(new_high_freq) = parameters.get("high_freq").and_then(|v| v.as_f64()) {
            if new_high_freq > self.low_freq && new_high_freq < self.sample_rate / 2.0 {
                self.high_freq = new_high_freq;
                updated = true;
            }
        }

        if let Some(new_sample_rate) = parameters.get("sample_rate").and_then(|v| v.as_f64()) {
            if new_sample_rate > 0.0 {
                self.sample_rate = new_sample_rate;
                updated = true;
            }
        }

        if let Some(new_order) = parameters.get("order").and_then(|v| v.as_u64()) {
            if new_order > 0 && new_order <= 20 {
                self.order = new_order as usize;
                updated = true;
            }
        }

        // Clear cached SOS if parameters were updated
        if updated {
            *self.cascade.lock().unwrap() = None;
        }

        Ok(updated)
    }
}

/// Butterworth lowpass filter
///
/// # Parameters
/// - `cutoff_freq`: Cutoff frequency in Hz
/// - `sample_rate`: Sample rate in Hz
/// - `order`: Filter order
#[derive(Debug)]
pub struct ButterLowpassFilter {
    cutoff_freq: f64,
    sample_rate: f64,
    order: usize,
    /// Computed at the first use after a change of parameter.
    cascade: Mutex<Option<SectionCascade>>,
}

impl ButterLowpassFilter {
    /// Create a new Butterworth lowpass filter
    pub fn new(cutoff_freq: f64, sample_rate: f64, order: usize) -> Self {
        Self {
            cutoff_freq,
            sample_rate,
            order,
            cascade: Mutex::new(None),
        }
    }

    /// Create a new Butterworth lowpass filter with default sample rate
    ///
    /// # Arguments
    /// * `cutoff_freq` - Cutoff frequency in Hz
    ///
    /// # Examples
    /// ```no_run
    /// use rust_photoacoustic::preprocessing::filter::scipy_butter_filter::ButterLowpassFilter;
    ///
    /// // Create filter that will be configured later with sample rate and order
    /// let filter = ButterLowpassFilter::new_builder(1000.0)
    ///     .with_sample_rate(48000.0)
    ///     .with_order(4);
    /// ```
    pub fn new_builder(cutoff_freq: f64) -> Self {
        Self {
            cutoff_freq,
            sample_rate: 48000.0, // Default sample rate
            order: 4,             // Default order
            cascade: Mutex::new(None),
        }
    }

    /// Set the sample rate for the filter (builder pattern)
    pub fn with_sample_rate(mut self, sample_rate: f64) -> Self {
        self.sample_rate = sample_rate;
        self
    }

    /// Set the filter order (builder pattern)
    pub fn with_order(mut self, order: usize) -> Self {
        self.order = order;
        self
    }

    /// Compute the sections of the filter.
    fn design(&self) -> Result<SectionCascade> {
        design_butterworth(
            FilterBandType::Lowpass,
            self.order,
            &[self.cutoff_freq],
            self.sample_rate,
        )
    }
}

impl Filter for ButterLowpassFilter {
    fn apply(&self, signal: &[f32]) -> Vec<f32> {
        apply_cascade(&self.cascade, || self.design(), signal)
    }

    fn fresh_copy(&self) -> Box<dyn Filter> {
        Box::new(Self::new(self.cutoff_freq, self.sample_rate, self.order))
    }

    fn update_config(&mut self, parameters: &Value) -> Result<bool> {
        let mut updated = false;

        if let Some(new_cutoff) = parameters.get("cutoff_freq").and_then(|v| v.as_f64()) {
            if new_cutoff > 0.0 && new_cutoff < self.sample_rate / 2.0 {
                self.cutoff_freq = new_cutoff;
                updated = true;
            }
        }

        if let Some(new_sample_rate) = parameters.get("sample_rate").and_then(|v| v.as_f64()) {
            if new_sample_rate > 0.0 {
                self.sample_rate = new_sample_rate;
                updated = true;
            }
        }

        if let Some(new_order) = parameters.get("order").and_then(|v| v.as_u64()) {
            if new_order > 0 && new_order <= 20 {
                self.order = new_order as usize;
                updated = true;
            }
        }

        if updated {
            *self.cascade.lock().unwrap() = None;
        }

        Ok(updated)
    }
}

/// Butterworth highpass filter
///
/// # Parameters
/// - `cutoff_freq`: Cutoff frequency in Hz
/// - `sample_rate`: Sample rate in Hz
/// - `order`: Filter order
#[derive(Debug)]
pub struct ButterHighpassFilter {
    cutoff_freq: f64,
    sample_rate: f64,
    order: usize,
    /// Computed at the first use after a change of parameter.
    cascade: Mutex<Option<SectionCascade>>,
}

impl ButterHighpassFilter {
    /// Create a new Butterworth highpass filter
    pub fn new(cutoff_freq: f64, sample_rate: f64, order: usize) -> Self {
        Self {
            cutoff_freq,
            sample_rate,
            order,
            cascade: Mutex::new(None),
        }
    }

    /// Create a new Butterworth highpass filter with default sample rate
    ///
    /// # Arguments
    /// * `cutoff_freq` - Cutoff frequency in Hz
    ///
    /// # Examples
    /// ```no_run
    /// use rust_photoacoustic::preprocessing::filter::scipy_butter_filter::ButterHighpassFilter;
    ///
    /// // Create filter that will be configured later with sample rate and order
    /// let filter = ButterHighpassFilter::new_builder(1000.0)
    ///     .with_sample_rate(48000.0)
    ///     .with_order(4);
    /// ```
    pub fn new_builder(cutoff_freq: f64) -> Self {
        Self {
            cutoff_freq,
            sample_rate: 48000.0, // Default sample rate
            order: 4,             // Default order
            cascade: Mutex::new(None),
        }
    }

    /// Set the sample rate for the filter (builder pattern)
    pub fn with_sample_rate(mut self, sample_rate: f64) -> Self {
        self.sample_rate = sample_rate;
        self
    }

    /// Set the filter order (builder pattern)
    pub fn with_order(mut self, order: usize) -> Self {
        self.order = order;
        self
    }

    /// Compute the sections of the filter.
    fn design(&self) -> Result<SectionCascade> {
        design_butterworth(
            FilterBandType::Highpass,
            self.order,
            &[self.cutoff_freq],
            self.sample_rate,
        )
    }
}

impl Filter for ButterHighpassFilter {
    fn apply(&self, signal: &[f32]) -> Vec<f32> {
        apply_cascade(&self.cascade, || self.design(), signal)
    }

    fn fresh_copy(&self) -> Box<dyn Filter> {
        Box::new(Self::new(self.cutoff_freq, self.sample_rate, self.order))
    }

    fn update_config(&mut self, parameters: &Value) -> Result<bool> {
        let mut updated = false;

        if let Some(new_cutoff) = parameters.get("cutoff_freq").and_then(|v| v.as_f64()) {
            if new_cutoff > 0.0 && new_cutoff < self.sample_rate / 2.0 {
                self.cutoff_freq = new_cutoff;
                updated = true;
            }
        }

        if let Some(new_sample_rate) = parameters.get("sample_rate").and_then(|v| v.as_f64()) {
            if new_sample_rate > 0.0 {
                self.sample_rate = new_sample_rate;
                updated = true;
            }
        }

        if let Some(new_order) = parameters.get("order").and_then(|v| v.as_u64()) {
            if new_order > 0 && new_order <= 20 {
                self.order = new_order as usize;
                updated = true;
            }
        }

        if updated {
            *self.cascade.lock().unwrap() = None;
        }

        Ok(updated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    // Helper function to generate a test signal
    fn generate_test_signal(sample_rate: f64, duration: f64, freq: f64) -> Vec<f32> {
        let samples = (sample_rate * duration) as usize;
        (0..samples)
            .map(|i| {
                let t = i as f64 / sample_rate;
                (2.0 * std::f64::consts::PI * freq * t).sin() as f32
            })
            .collect()
    }

    #[test]
    fn test_butter_bandpass_basic() {
        let filter = ButterBandpassFilter::new(1000.0, 2000.0, 8000.0, 4);
        // Generate a 0.1 second signal (800 samples) at 8kHz with mixed frequencies
        let input = generate_test_signal(8000.0, 0.1, 1500.0); // 1.5kHz tone (should pass)
        let output = filter.apply(&input);
        assert_eq!(output.len(), input.len());
        // Signal should not be completely zero after filtering
        assert!(output.iter().any(|&x| x.abs() > 1e-6));
    }

    #[test]
    fn test_butter_lowpass_basic() {
        let filter = ButterLowpassFilter::new(1000.0, 8000.0, 4);
        // Generate a 0.1 second signal (800 samples) at 8kHz with 500Hz tone (should pass)
        let input = generate_test_signal(8000.0, 0.1, 500.0);
        let output = filter.apply(&input);
        assert_eq!(output.len(), input.len());
        // Signal should not be completely zero after filtering
        assert!(output.iter().any(|&x| x.abs() > 1e-6));
    }

    #[test]
    fn test_butter_highpass_basic() {
        let filter = ButterHighpassFilter::new(1000.0, 8000.0, 4);
        // Generate a 0.1 second signal (800 samples) at 8kHz with 2kHz tone (should pass)
        let input = generate_test_signal(8000.0, 0.1, 2000.0);
        let output = filter.apply(&input);
        assert_eq!(output.len(), input.len());
        // Signal should not be completely zero after filtering
        assert!(output.iter().any(|&x| x.abs() > 1e-6));
    }

    #[test]
    fn test_config_update() {
        let mut filter = ButterBandpassFilter::new(1000.0, 2000.0, 8000.0, 4);
        let params = serde_json::json!({
            "low_freq": 500.0,
            "high_freq": 3000.0,
            "order": 6
        });
        let result = filter.update_config(&params);
        assert!(result.is_ok());
        assert!(result.unwrap());
        assert_eq!(filter.low_freq, 500.0);
        assert_eq!(filter.high_freq, 3000.0);
        assert_eq!(filter.order, 6);
    }
}

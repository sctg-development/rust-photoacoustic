// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Computing nodes: they read the signal, leave it unchanged and publish results.
//!
//! # What a published result means
//!
//! Every result carries a [`MeasurementStatus`] and the instant at which the sound was recorded.
//! Two rules protect the user of the analyser, because a plausible but false concentration is worse
//! than no concentration at all:
//!
//! - when the signal cannot be trusted (saturation, silent microphone, no line above the noise), the
//!   nodes publish a result *without value* (NaN) and the reason. They never keep the last value;
//! - a result is dated with its frame, never with the time of the computation. A result computed
//!   again from old data therefore still looks old.
//!
//! # Units of the amplitude
//!
//! Amplitudes are linear: 1.0 is a sine wave that fills the whole range of the converter. The
//! photoacoustic signal is proportional to the concentration, so the calibration needs this linear
//! value. Decibels are for people, alarms and registers only: see [`amplitude_to_db`].

use crate::processing::ProcessingData;
use rocket_okapi::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::RwLock;

pub mod action_drivers;
pub mod action_trait;
pub mod concentration;
pub mod lock_in;
pub mod peak_finder;
pub mod universal_action;

/// Amplitude shown as 0 dB: one thousandth of full scale.
///
/// Full scale is thus 60 dB. The levels stay those of the versions that published the raw magnitude
/// of a 4096-point FFT (60.2 dB at full scale), so the alarm thresholds and the supervision systems
/// already installed keep their meaning.
pub const AMPLITUDE_REFERENCE: f32 = 1e-3;

/// Lowest level returned by [`amplitude_to_db`], instead of minus infinity for a null signal.
const LOWEST_LEVEL_DB: f32 = -120.0;

/// Age beyond which a result no longer describes the gas in the cell.
///
/// Shared by the API, the Modbus server and the alarms: they must agree on what is out of date.
pub const MAX_RESULT_AGE: Duration = Duration::from_secs(30);

/// Longest wait for the shared state. Its other users hold it for the time of a copy only.
const STATE_LOCK_LIMIT: Duration = Duration::from_millis(5);

/// Converts a linear amplitude into decibels, for display, alarms and registers.
///
/// # Arguments
///
/// * `amplitude` - fraction of full scale (1.0 = full scale). The sign given by a lock-in is ignored:
///   a level has none
///
/// # Returns
///
/// The level relative to [`AMPLITUDE_REFERENCE`], never below -120 dB. NaN stays NaN: the absence of
/// a measurement must not become a very low level.
pub fn amplitude_to_db(amplitude: f32) -> f32 {
    if amplitude.is_nan() {
        return f32::NAN;
    }
    (20.0 * (amplitude.abs() / AMPLITUDE_REFERENCE).log10()).max(LOWEST_LEVEL_DB)
}

/// Tells whether a result can be used, and otherwise why.
///
/// The order of the variants has no meaning. The names are part of the JSON interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementStatus {
    /// The value can be used.
    #[default]
    Valid,
    /// The concentration is above the range of the node: the value is the upper limit of this range.
    /// It is still published, because a leak must not look like a failure of the analyser.
    OverRange,
    /// The input of the converter is close to its limit: the amplitude is underestimated.
    Saturated,
    /// A microphone delivers a constant signal: broken, unplugged or muted.
    SilentInput,
    /// The samples are not numbers, usually after a fault of a filter or of a script.
    InvalidSamples,
    /// No line stands out of the noise in the search range.
    NoPeak,
    /// A line exists but is below the minimum amplitude of the concentration node.
    SignalTooLow,
    /// The calibration polynomial gives no number.
    CalculationFailed,
    /// The lock-in has no usable signal in phase with the light: cable, channel or modulation.
    NoReference,
    /// The lock-in has not averaged enough frames yet. Normal after a start or a change of setting.
    Averaging,
}

impl MeasurementStatus {
    /// Returns true when the published value may be read.
    pub fn is_usable(self) -> bool {
        matches!(self, Self::Valid | Self::OverRange)
    }

    /// Name used in the JSON interface, the logs and the alarms.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Valid => "valid",
            Self::OverRange => "over_range",
            Self::Saturated => "saturated",
            Self::SilentInput => "silent_input",
            Self::InvalidSamples => "invalid_samples",
            Self::NoPeak => "no_peak",
            Self::SignalTooLow => "signal_too_low",
            Self::CalculationFailed => "calculation_failed",
            Self::NoReference => "no_reference",
            Self::Averaging => "averaging",
        }
    }
}

impl std::fmt::Display for MeasurementStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Level of the microphones before any processing, for one frame.
///
/// It is measured at the input of the graph: after a subtraction and a filter, a saturated or a dead
/// microphone cannot be recognised any more.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputLevel {
    /// Highest absolute sample of the two channels (1.0 = full scale).
    pub peak: f32,
    /// A channel that the graph needs is constant during the whole frame.
    pub silent: bool,
}

impl InputLevel {
    /// Measures a frame.
    ///
    /// # Arguments
    ///
    /// * `channel_a`, `channel_b` - raw samples; an empty channel is absent and thus ignored
    /// * `both_needed` - true when the graph combines the two channels. The loss of one microphone
    ///   then divides the signal by two without any other sign. Otherwise a single microphone may be
    ///   connected on purpose, and only the silence of every channel is a fault.
    pub fn measure(channel_a: &[f32], channel_b: &[f32], both_needed: bool) -> Self {
        let channels = [channel_a, channel_b];
        let present = channels.iter().filter(|c| !c.is_empty());
        // Constant and not only null: a disconnected input often keeps an offset.
        let silent = present
            .clone()
            .filter(|c| c.iter().all(|x| *x == c[0]))
            .count();
        let total = present.count();
        Self {
            peak: channels
                .iter()
                .flat_map(|c| c.iter())
                .fold(0.0, |max, x| max.max(x.abs())),
            silent: if both_needed {
                silent > 0
            } else {
                total > 0 && silent == total
            },
        }
    }
}

/// Instant at which the data was recorded.
///
/// # Returns
///
/// The timestamp of the frame. The current time replaces it only when the frame has none (0), or for
/// a final result, which carries no measurement for the computing nodes.
pub fn recorded_at(data: &ProcessingData) -> SystemTime {
    match data.timestamp() {
        Some(ms) if ms > 0 => UNIX_EPOCH + Duration::from_millis(ms),
        _ => SystemTime::now(),
    }
}

/// Runs `action` on the locked shared state, trying again for a few milliseconds if it is in use.
///
/// The nodes are synchronous and run on the asynchronous runtime, where a blocking lock is
/// forbidden. A single attempt used to lose a result each time a client was reading.
///
/// # Returns
///
/// `None` when the state stayed locked for too long: the caller then has to say so.
pub(crate) fn update_state<R>(
    state: &SharedComputingState,
    action: impl FnOnce(&mut ComputingSharedData) -> R,
) -> Option<R> {
    let start = Instant::now();
    loop {
        if let Ok(mut guard) = state.try_write() {
            return Some(action(&mut guard));
        }
        if start.elapsed() > STATE_LOCK_LIMIT {
            return None;
        }
        std::thread::yield_now();
    }
}

/// Result data from a peak finder or a lock-in node
#[derive(Debug, Clone)]
pub struct PeakResult {
    /// Detected peak frequency in Hz, NaN when `status` is not usable
    pub frequency: f32,
    /// Linear amplitude of the line, as a fraction of full scale (1.0 = full scale sine wave), NaN
    /// when `status` is not usable. A lock-in whose phase is set may give a negative value: noise
    /// around zero, or a signal in opposition
    pub amplitude: f32,
    /// Concentration in parts per million (ppm), written by the concentration node
    pub concentration_ppm: Option<f32>,
    /// Whether the values can be used, and otherwise why
    pub status: MeasurementStatus,
    /// Instant at which the sound was recorded, not the one of the computation
    pub timestamp: SystemTime,
    /// Coherence score for this detection (0.0 to 1.0)
    pub coherence_score: f32,
    /// Additional details, such as the phase and the noise measured by a lock-in
    pub processing_metadata: HashMap<String, String>,
}

impl PeakResult {
    /// Result of an analysis that gives no value.
    ///
    /// # Arguments
    ///
    /// * `status` - the reason
    /// * `timestamp` - instant of the refused data
    pub fn without_value(status: MeasurementStatus, timestamp: SystemTime) -> Self {
        Self {
            frequency: f32::NAN,
            amplitude: f32::NAN,
            concentration_ppm: None,
            status,
            timestamp,
            coherence_score: 0.0,
            processing_metadata: HashMap::new(),
        }
    }
}

/// Result data from a concentration calculation node
#[derive(Debug, Clone)]
pub struct ConcentrationResult {
    /// Calculated concentration in parts per million (ppm), NaN when `status` is not usable.
    /// Slightly negative values are normal near zero: hiding them would bias every average.
    pub concentration_ppm: f64,
    /// Whether the concentration can be used, and otherwise why
    pub status: MeasurementStatus,
    /// Source PeakFinderNode ID that provided the amplitude data
    pub source_peak_finder_id: String,
    /// Spectral line identifier (e.g., "CO2_line", "CH4_line")
    pub spectral_line_id: Option<String>,
    /// Polynomial coefficients used for this calculation [a₀, a₁, a₂, a₃, a₄]
    pub polynomial_coefficients: [f64; 5],
    /// Source peak amplitude used for calculation (linear, fraction of full scale)
    pub source_amplitude: f32,
    /// Source peak frequency
    pub source_frequency: f32,
    /// Whether temperature compensation was really applied. Always false today: no compensation is
    /// written yet, even when the configuration asks for it
    pub temperature_compensated: bool,
    /// Instant at which the sound was recorded: the same as the source peak
    pub timestamp: SystemTime,
    /// Additional metadata for this concentration calculation
    pub processing_metadata: HashMap<String, String>,
}

/// Shared data structure for computing nodes
///
/// This structure holds the results of analytical computations performed by computing nodes.
/// It's designed to be shared between nodes via Arc<RwLock<ComputingSharedData>> for
/// thread-safe access in a real-time processing environment.
///
/// # Fields
///
/// - `peak_results`: HashMap of peak detection results from multiple nodes, keyed by node ID
/// - `concentration_results`: HashMap of concentration calculation results from multiple nodes, keyed by node ID
/// - `peak_frequency`: Detected resonance frequency in Hz (legacy, use peak_results)
/// - `input_level`: Level of the microphones in the current frame, written by the graph
/// - `peak_amplitude`: Linear amplitude of the detected peak (legacy, use peak_results)
/// - `concentration_ppm`: Calculated gas concentration in ppm (legacy, use concentration_results)
/// - `polynomial_coefficients`: Coefficients for 4th-degree polynomial concentration calculation (legacy)
/// - `last_update`: Timestamp of the last update for data validation
#[derive(Debug, Clone)]
pub struct ComputingSharedData {
    /// Peak detection results from multiple nodes, keyed by node ID
    pub peak_results: HashMap<String, PeakResult>,

    /// Concentration calculation results from multiple nodes, keyed by node ID
    pub concentration_results: HashMap<String, ConcentrationResult>,

    /// Level of the microphones in the current frame; `None` outside a processing graph
    pub input_level: Option<InputLevel>,

    // Legacy fields for backward compatibility: `None` when the latest result is not usable
    pub peak_frequency: Option<f32>,
    pub peak_amplitude: Option<f32>,
    pub concentration_ppm: Option<f32>,
    pub polynomial_coefficients: [f64; 5], // a₀ + a₁x + a₂x² + a₃x³ + a₄x⁴
    pub last_update: SystemTime,
}

impl Default for ComputingSharedData {
    fn default() -> Self {
        Self {
            peak_results: HashMap::new(),
            concentration_results: HashMap::new(),
            input_level: None,
            peak_frequency: None,
            peak_amplitude: None,
            concentration_ppm: None,
            polynomial_coefficients: [0.0; 5],
            last_update: SystemTime::now(),
        }
    }
}

impl ComputingSharedData {
    /// Get peak result for a specific node ID
    pub fn get_peak_result(&self, node_id: &str) -> Option<&PeakResult> {
        self.peak_results.get(node_id)
    }

    /// Update peak result for a specific node ID
    pub fn update_peak_result(&mut self, node_id: String, result: PeakResult) {
        // Update the HashMap
        self.peak_results.insert(node_id.clone(), result.clone());

        // Update legacy fields for backward compatibility
        // Use the most recent result (this one) for legacy fields
        let usable = result.status.is_usable();
        self.peak_frequency = usable.then_some(result.frequency);
        self.peak_amplitude = usable.then_some(result.amplitude);
        self.concentration_ppm = result.concentration_ppm.filter(|_| usable);
        self.last_update = result.timestamp;
    }

    /// Get concentration result for a specific node ID
    pub fn get_concentration_result(&self, node_id: &str) -> Option<&ConcentrationResult> {
        self.concentration_results.get(node_id)
    }

    /// Update concentration result for a specific node ID
    pub fn update_concentration_result(&mut self, node_id: String, result: ConcentrationResult) {
        // Update the HashMap
        self.concentration_results
            .insert(node_id.clone(), result.clone());

        // Update legacy fields for backward compatibility
        // Use the most recent result (this one) for legacy fields
        self.concentration_ppm = result
            .status
            .is_usable()
            .then_some(result.concentration_ppm as f32);
        self.polynomial_coefficients = result.polynomial_coefficients;
        self.last_update = result.timestamp;
    }

    /// Get the most recent peak result across all nodes
    ///
    /// Every node of a graph dates its result with the same frame. The first identifier in
    /// alphabetical order then decides: the order of a `HashMap` changes at each start.
    pub fn get_latest_peak_result(&self) -> Option<&PeakResult> {
        self.peak_results
            .iter()
            .max_by(|(id_a, a), (id_b, b)| {
                a.timestamp.cmp(&b.timestamp).then_with(|| id_b.cmp(id_a))
            })
            .map(|(_, result)| result)
    }

    /// Get the most recent concentration result across all nodes
    ///
    /// Same rule as [`Self::get_latest_peak_result`] for results of the same frame.
    pub fn get_latest_concentration_result(&self) -> Option<&ConcentrationResult> {
        self.concentration_results
            .iter()
            .max_by(|(id_a, a), (id_b, b)| {
                a.timestamp.cmp(&b.timestamp).then_with(|| id_b.cmp(id_a))
            })
            .map(|(_, result)| result)
    }

    /// Get all node IDs that have peak results
    pub fn get_peak_finder_node_ids(&self) -> Vec<String> {
        self.peak_results.keys().cloned().collect()
    }

    /// Get all node IDs that have concentration results
    pub fn get_concentration_node_ids(&self) -> Vec<String> {
        self.concentration_results.keys().cloned().collect()
    }

    /// Check if a node has a usable peak recorded within the last 30 seconds
    ///
    /// A recent failure is not recent data: it returns false.
    pub fn has_recent_peak_data(&self, node_id: &str) -> bool {
        self.peak_results
            .get(node_id)
            .is_some_and(|r| r.status.is_usable() && is_recent(r.timestamp))
    }

    /// Check if a node has a usable concentration recorded within the last 30 seconds
    ///
    /// A recent failure is not recent data: it returns false.
    pub fn has_recent_concentration_data(&self, node_id: &str) -> bool {
        self.concentration_results
            .get(node_id)
            .is_some_and(|r| r.status.is_usable() && is_recent(r.timestamp))
    }
}

/// Returns true when a result is not older than [`MAX_RESULT_AGE`].
///
/// An instant in the future is recent: the clock of the computer was set back.
pub fn is_recent(at: SystemTime) -> bool {
    at.elapsed().map_or(true, |age| age <= MAX_RESULT_AGE)
}

/// Type alias for thread-safe access to computing shared data
pub type SharedComputingState = Arc<RwLock<ComputingSharedData>>;

// Re-export for easier access
pub use action_trait::{
    ActionHistoryEntry, ActionNode, ActionNodeHelper, ActionTrigger, CircularBuffer,
};
pub use concentration::ConcentrationNode;
pub use lock_in::LockInNode;
pub use peak_finder::PeakFinderNode;
pub use universal_action::UniversalActionNode;

#[cfg(test)]
mod tests {
    use super::*;

    /// The levels must stay those of the clients already installed, and "no value" must not become a
    /// level.
    #[test]
    fn decibels_keep_the_absence_of_a_value() {
        assert!((amplitude_to_db(1.0) - 60.0).abs() < 1e-4);
        assert!(amplitude_to_db(1e-3).abs() < 1e-4);
        assert_eq!(amplitude_to_db(0.0), -120.0);
        assert_eq!(amplitude_to_db(-0.5), amplitude_to_db(0.5));
        assert!(amplitude_to_db(f32::NAN).is_nan());
    }

    /// One dead microphone halves a differential signal: a fault. The same silence is normal when the
    /// graph uses a single microphone.
    #[test]
    fn a_silent_channel_matters_only_if_it_is_used() {
        let (sound, dead, offset) = ([0.5, -0.9], [0.0, 0.0], [0.2, 0.2]);
        for silent in [dead, offset] {
            assert!(InputLevel::measure(&sound, &silent, true).silent);
            assert!(!InputLevel::measure(&sound, &silent, false).silent);
            assert!(InputLevel::measure(&silent, &silent, false).silent);
        }
        // A mono source has no second channel at all.
        let mono = InputLevel::measure(&sound, &[], true);
        assert_eq!((mono.silent, mono.peak), (false, 0.9));
    }

    /// The frame gives the date: a computation made later must not rejuvenate it.
    #[test]
    fn results_are_dated_by_their_frame() {
        let frame = |timestamp| ProcessingData::SingleChannel {
            samples: vec![],
            sample_rate: 48_000,
            timestamp,
            frame_number: 0,
        };
        let at = recorded_at(&frame(1_500));
        assert_eq!(at, UNIX_EPOCH + Duration::from_millis(1_500));
        assert!(!is_recent(at));
        assert!(is_recent(recorded_at(&frame(0))), "no timestamp: now");
    }
}

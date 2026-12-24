// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! This module implements the PeakFinder node, which is used to find peaks in a signal.
//!
//! The PeakFinder is a specialized ComputingNode that implements the ProcessingNode trait.
//! It performs spectral analysis on input signals to detect frequency peaks while passing
//! the original data through unchanged. This enables real-time peak detection for
//! photoacoustic applications where the resonance frequency needs to be tracked.
//!
//! # Features
//!
//! - **FFT-based spectral analysis**: Uses Fast Fourier Transform for frequency domain analysis
//! - **Peak detection against the noise**: a line is accepted only if it stands out of the noise
//!   measured around it
//! - **Linear, calibrated amplitude**: 1.0 is a full-scale sine wave, whatever the FFT size and the
//!   position of the frequency between two bins
//! - **No value rather than a false one**: a saturated or silent input, or the absence of a line,
//!   publishes a result without value and its reason (see [`MeasurementStatus`])
//! - **Pass-through processing**: Original signal data flows unchanged to next node
//! - **Shared state updates**: Peak detection results are stored in global shared state
//! - **Temporal coherence filtering**: Eliminates spurious peaks through temporal consistency
//! - **Moving average smoothing**: Provides stability in peak frequency tracking
//! - **Global parameter integration**: Uses photoacoustic.sample_rate and photoacoustic.frame_size
//!
//! # Configuration
//!
//! The PeakFinderNode uses a restrictive configuration approach:
//! - `sample_rate` is automatically set from `photoacoustic.sample_rate` (global config)
//! - `fft_size` is automatically set from `photoacoustic.frame_size` (global config)
//! - Only node-specific parameters can be configured directly:
//!   - `detection_threshold`: Minimum amplitude relative to the strongest line of the whole
//!     spectrum (0.0-1.0)
//!   - `min_snr`: Minimum ratio between the line and the noise around it (default 5, 14 dB)
//!   - `saturation_level`: Highest accepted level at the input of the converter (default 0.8)
//!   - `frequency_min`: Lower bound of frequency range to analyze (Hz)
//!   - `frequency_max`: Upper bound of frequency range to analyze (Hz)
//!   - `smoothing_factor`: Moving average smoothing factor (0.0-1.0)
//!
//! This design ensures consistency with the global photoacoustic system configuration
//! and prevents configuration mismatches that could lead to incorrect analysis.
//!
//! # Usage
//!
//! ```rust
//! use rust_photoacoustic::processing::computing_nodes::peak_finder::PeakFinderNode;
//! use rust_photoacoustic::processing::{ProcessingNode, ProcessingData};
//! use rust_photoacoustic::acquisition::AudioFrame;
//!
//! let mut peak_finder = PeakFinderNode::new("peak_detector".to_string())
//!     .with_detection_threshold(0.1)
//!     .with_frequency_range(800.0, 1200.0)
//!     .with_smoothing_factor(0.8);
//!
//! // Create some test audio data
//! let audio_frame = AudioFrame {
//!     channel_a: vec![0.1, 0.2, 0.3, 0.4],
//!     channel_b: vec![0.05, 0.15, 0.25, 0.35],
//!     extra_channels: vec![],
//!     sample_rate: 48000,
//!     timestamp: 1000,
//!     frame_number: 1,
//! };
//! let input_data = ProcessingData::AudioFrame(audio_frame);
//!
//! // Process audio data (data passes through unchanged)
//! let output = peak_finder.process(input_data).unwrap();
//!
//! // Peak results are available in shared state
//! let shared_state = peak_finder.get_shared_state();
//! {
//!     let state = shared_state.try_read().unwrap();
//!     if let Some(peak_freq) = state.peak_frequency {
//!         println!("Detected peak at {} Hz", peak_freq);
//!     }
//! }
//! ```

use crate::processing::computing_nodes::{
    amplitude_to_db, recorded_at, update_state, ComputingSharedData, MeasurementStatus, PeakResult,
    SharedComputingState,
};
use crate::processing::nodes::ProcessingMetadata;
use crate::processing::{ProcessingData, ProcessingNode};
use anyhow::{anyhow, Result};
use log::{debug, info, warn};
use num_complex;
use realfft::{RealFftPlanner, RealToComplex};
use rustfft::{num_complex::Complex, FftPlanner};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::RwLock;

/// Default minimum ratio between a line and the noise around it.
///
/// Measured on pure noise with the usual search range (38 bins): the highest bin is about 2.4 times
/// the median, and exceeds 5 times in 6 frames out of 10 000. The coherence filter then asks for
/// several such frames in a row at the same frequency.
const DEFAULT_MIN_SNR: f32 = 5.0;

/// Default highest accepted input level, as a fraction of full scale.
///
/// The margin covers the resonances and shocks that last less than one frame: a converter near its
/// limit already distorts, which lowers the amplitude without any visible sign.
const DEFAULT_SATURATION_LEVEL: f32 = 0.8;

/// Bins on each side of a line that belong to it. The main lobe of the Hann window is 2 bins wide on
/// each side; the third one covers a line located between two bins.
const LINE_HALF_WIDTH: usize = 3;

/// Fewest bins used to estimate the noise. A narrow search range does not hold enough of them: the
/// neighbours are then used too.
const MIN_NOISE_BINS: usize = 16;

/// Lines below this amplitude are rounding errors of the computation, not sound: it is 60 times less
/// than the smallest step of a 24-bit converter.
const NUMERICAL_FLOOR: f32 = 1e-9;

/// A computing node that performs real-time peak detection in the frequency domain
///
/// This node implements spectral analysis using FFT to detect frequency peaks in audio signals.
/// It's designed as a pass-through node that doesn't modify the signal data but extracts
/// analytical information for use by other nodes in the processing graph.
///
/// The peak detection algorithm uses:
/// - FFT-based spectral analysis with configurable window size
/// - Detection of the highest local maximum of the range, compared with the surrounding noise
/// - Interpolation between bins for the frequency and the amplitude
/// - Temporal coherence filtering to eliminate spurious detections
/// - Moving average smoothing for stable frequency tracking
/// - Frequency range limiting for focused analysis
pub struct PeakFinderNode {
    /// Unique identifier for this node
    id: String,

    /// Minimum amplitude relative to the strongest line of the whole spectrum (0.0 to 1.0)
    detection_threshold: f32,

    /// Minimum ratio between the line and the median of the noise around it
    min_snr: f32,

    /// Highest accepted level at the input of the converter (1.0 = full scale)
    saturation_level: f32,

    /// Lower bound of frequency range to analyze (Hz)
    frequency_min: f32,

    /// Upper bound of frequency range to analyze (Hz)
    frequency_max: f32,

    /// FFT window size (must be power of 2)
    fft_size: usize,

    /// Sample rate for frequency calculations
    sample_rate: u32,

    /// Smoothing factor for moving average (0.0 = no smoothing, 1.0 = maximum smoothing)
    smoothing_factor: f32,

    /// Number of consecutive detections required for validation
    coherence_threshold: usize,

    /// Shared state for communicating results to other nodes
    shared_state: Arc<RwLock<ComputingSharedData>>,

    /// FFT planner for efficient computation
    fft_planner: RealFftPlanner<f32>,

    /// Cached FFT instance
    fft: Option<Arc<dyn RealToComplex<f32>>>,

    /// Latest samples, at most one FFT window: older ones would only delay the result
    sample_buffer: VecDeque<f32>,

    /// History of recent peak detections for coherence filtering
    peak_history: VecDeque<Option<f32>>,

    /// Current smoothed peak frequency
    smoothed_frequency: Option<f32>,

    /// Frames in a row without a validated line
    misses: usize,

    /// Fault of a recent frame, and how many good samples are still needed to push the bad ones out
    /// of the FFT window
    fault: Option<(MeasurementStatus, usize)>,

    /// Status of the latest published result, to log the changes only
    last_status: Option<MeasurementStatus>,

    /// Statistics for monitoring performance
    processing_count: u64,
    last_detection_time: Option<SystemTime>,
}

impl PeakFinderNode {
    /// Create a new PeakFinder node with default parameters
    ///
    /// Default configuration:
    /// - Detection threshold: 0.1 (10% of the strongest line of the spectrum)
    /// - Minimum signal-to-noise ratio: 5
    /// - Saturation level: 0.8 (80% of full scale)
    /// - Frequency range: 20 Hz to 20 kHz (full audio spectrum)
    /// - FFT size: 2048 samples
    /// - Sample rate: 48 kHz
    /// - Smoothing factor: 0.7 (moderate smoothing)
    /// - Coherence threshold: 3 consecutive detections
    ///
    /// # Arguments
    ///
    /// * `id` - Unique identifier for this node
    ///
    /// # Returns
    ///
    /// A new PeakFinderNode instance with default configuration
    pub fn new(id: String) -> Self {
        let fft_size = 2048;
        let mut fft_planner = RealFftPlanner::<f32>::new();
        let fft = Some(fft_planner.plan_fft_forward(fft_size));

        Self {
            id,
            detection_threshold: 0.1,
            min_snr: DEFAULT_MIN_SNR,
            saturation_level: DEFAULT_SATURATION_LEVEL,
            frequency_min: 20.0,
            frequency_max: 20000.0,
            fft_size,
            sample_rate: 48000,
            smoothing_factor: 0.7,
            coherence_threshold: 3,
            shared_state: Arc::new(RwLock::new(ComputingSharedData::default())),
            fft_planner,
            fft,
            sample_buffer: VecDeque::with_capacity(fft_size * 2),
            peak_history: VecDeque::with_capacity(10),
            smoothed_frequency: None,
            misses: 0,
            fault: None,
            last_status: None,
            processing_count: 0,
            last_detection_time: None,
        }
    }

    /// Create a new PeakFinder node with an external shared computing state
    ///
    /// This constructor allows sharing the computing state between multiple nodes,
    /// enabling centralized management of analytical results. If no shared state
    /// is provided, creates a new one.
    ///
    /// # Arguments
    ///
    /// * `id` - Unique identifier for this node
    /// * `shared_state` - Optional external shared computing state
    ///
    /// # Returns
    ///
    /// A new PeakFinderNode instance with the provided or new shared state
    pub fn new_with_shared_state(id: String, shared_state: Option<SharedComputingState>) -> Self {
        let fft_size = 2048;
        let mut fft_planner = RealFftPlanner::<f32>::new();
        let fft = Some(fft_planner.plan_fft_forward(fft_size));

        let shared_state =
            shared_state.unwrap_or_else(|| Arc::new(RwLock::new(ComputingSharedData::default())));

        Self {
            id,
            detection_threshold: 0.1,
            min_snr: DEFAULT_MIN_SNR,
            saturation_level: DEFAULT_SATURATION_LEVEL,
            frequency_min: 20.0,
            frequency_max: 20000.0,
            fft_size,
            sample_rate: 48000,
            smoothing_factor: 0.7,
            coherence_threshold: 3,
            shared_state,
            fft_planner,
            fft,
            sample_buffer: VecDeque::with_capacity(fft_size * 2),
            peak_history: VecDeque::with_capacity(10),
            smoothed_frequency: None,
            misses: 0,
            fault: None,
            last_status: None,
            processing_count: 0,
            last_detection_time: None,
        }
    }

    /// Set the detection threshold for peak identification
    ///
    /// # Arguments
    ///
    /// * `threshold` - Minimum amplitude (0.0 to 1.0) relative to the strongest line of the whole
    ///   spectrum. It rejects the residue of a strong noise located outside the search range.
    ///
    /// # Returns
    ///
    /// Self for method chaining
    pub fn with_detection_threshold(mut self, threshold: f32) -> Self {
        self.detection_threshold = threshold.clamp(0.0, 1.0);
        self
    }

    /// Set the minimum ratio between the line and the noise around it
    ///
    /// # Arguments
    ///
    /// * `ratio` - linear ratio to the median of the noise, at least 1. Lower values follow weaker
    ///   signals but accept noise more often.
    ///
    /// # Returns
    ///
    /// Self for method chaining
    pub fn with_min_snr(mut self, ratio: f32) -> Self {
        self.min_snr = ratio.max(1.0);
        self
    }

    /// Set the input level above which the measurement is refused
    ///
    /// It only acts inside a processing graph, which measures the level of the raw microphones.
    ///
    /// # Arguments
    ///
    /// * `level` - fraction of full scale, limited to 0.1..1.0. At 1.0 only a sample at full scale
    ///   is refused.
    ///
    /// # Returns
    ///
    /// Self for method chaining
    pub fn with_saturation_level(mut self, level: f32) -> Self {
        self.saturation_level = level.clamp(0.1, 1.0);
        self
    }

    /// Set the frequency range for analysis
    ///
    /// # Arguments
    ///
    /// * `min_freq` - Lower bound of frequency range (Hz)
    /// * `max_freq` - Upper bound of frequency range (Hz)
    ///
    /// # Returns
    ///
    /// Self for method chaining
    pub fn with_frequency_range(mut self, min_freq: f32, max_freq: f32) -> Self {
        self.frequency_min = min_freq.max(0.0);
        self.frequency_max = max_freq.min(self.sample_rate as f32 / 2.0);
        self
    }

    /// Set the FFT window size
    ///
    /// # Arguments
    ///
    /// * `size` - FFT window size (must be power of 2)
    ///
    /// # Returns
    ///
    /// Self for method chaining
    pub fn with_fft_size(mut self, size: usize) -> Self {
        if size.is_power_of_two() && size >= 64 {
            self.fft_size = size;
            self.fft = Some(self.fft_planner.plan_fft_forward(size));
            self.sample_buffer = VecDeque::with_capacity(size * 2);
        } else {
            // Silent, it would change the frequency resolution without any explanation.
            warn!(
                "Peak finder '{}': FFT size {} refused (power of two, at least 64): keeping {}",
                self.id, size, self.fft_size
            );
        }
        self
    }

    /// Set the sample rate for frequency calculations
    ///
    /// # Arguments
    ///
    /// * `rate` - Sample rate in Hz
    ///
    /// # Returns
    ///
    /// Self for method chaining
    pub fn with_sample_rate(mut self, rate: u32) -> Self {
        self.sample_rate = rate;
        self.frequency_max = self.frequency_max.min(rate as f32 / 2.0);
        self
    }

    /// Set the smoothing factor for moving average
    ///
    /// # Arguments
    ///
    /// * `factor` - Smoothing factor (0.0 = no smoothing, 1.0 = maximum smoothing)
    ///
    /// # Returns
    ///
    /// Self for method chaining
    pub fn with_smoothing_factor(mut self, factor: f32) -> Self {
        self.smoothing_factor = factor.clamp(0.0, 1.0);
        self
    }

    /// Get access to the shared state for reading results
    ///
    /// # Returns
    ///
    /// Arc<RwLock<ComputingSharedData>> for thread-safe access to computation results
    pub fn get_shared_state(&self) -> Arc<RwLock<ComputingSharedData>> {
        Arc::clone(&self.shared_state)
    }

    /// Search the photoacoustic line in the latest FFT window
    ///
    /// # Returns
    ///
    /// `(frequency in Hz, linear amplitude)` of the line, `None` when nothing stands out of the
    /// noise. An error means that the FFT itself failed.
    fn analyze_spectrum(&mut self) -> Result<Option<(f32, f32)>> {
        let amplitudes = self.amplitude_spectrum()?;
        let Some(bin) = self.find_line(&amplitudes) else {
            return Ok(None);
        };
        let (position, amplitude) = interpolate_hann(&amplitudes, bin);
        let resolution = self.sample_rate as f32 / self.fft_size as f32;
        Ok(Some((position * resolution, amplitude)))
    }

    /// Amplitude of the sine wave that would explain each bin alone (1.0 = full scale)
    ///
    /// The division by the sum of the window makes the result independent of the FFT size. The same
    /// calibration then stays valid when `frame_size` changes.
    fn amplitude_spectrum(&self) -> Result<Vec<f32>> {
        let n = self.fft_size;
        let mut window_sum = 0.0f32;
        // Hann window: it keeps a strong line from spreading over the whole spectrum.
        let mut samples: Vec<f32> = self
            .sample_buffer
            .iter()
            .enumerate()
            .map(|(i, x)| {
                let phase = 2.0 * std::f32::consts::PI * i as f32 / n as f32;
                let window = 0.5 * (1.0 - phase.cos());
                window_sum += window;
                x * window
            })
            .collect();
        let mut spectrum = vec![num_complex::Complex::new(0.0f32, 0.0f32); n / 2 + 1];
        self.fft
            .as_ref()
            .ok_or_else(|| anyhow!("FFT not initialized"))?
            .process(&mut samples, &mut spectrum)
            .map_err(|e| anyhow!("FFT processing failed: {:?}", e))?;
        // Factor 2: a real sine wave shares its energy with the negative frequencies.
        Ok(spectrum
            .iter()
            .map(|c| 2.0 * c.norm() / window_sum)
            .collect())
    }

    /// Bin of the photoacoustic line, if there is one in the search range
    ///
    /// Only local maxima are considered. The highest bin of the range may otherwise be its edge,
    /// raised by a strong noise located outside.
    fn find_line(&self, amplitudes: &[f32]) -> Option<usize> {
        let resolution = self.sample_rate as f32 / self.fft_size as f32;
        // A local maximum needs a neighbour on each side. Bin 0 is the offset of the converter.
        let min_bin = ((self.frequency_min / resolution) as usize).max(1);
        let max_bin = ((self.frequency_max / resolution) as usize).min(amplitudes.len() - 2);
        if min_bin >= max_bin {
            return None;
        }
        let bin = (min_bin..=max_bin)
            .filter(|&k| amplitudes[k] >= amplitudes[k - 1] && amplitudes[k] >= amplitudes[k + 1])
            .max_by(|&i, &j| amplitudes[i].total_cmp(&amplitudes[j]))?;
        let amplitude = amplitudes[bin];

        // The offset spreads to bin 1 because of the window: it is not a line either.
        let strongest = amplitudes[2..].iter().copied().fold(0.0, f32::max);
        let noise = noise_floor(amplitudes, min_bin..=max_bin, bin);
        (amplitude > NUMERICAL_FLOOR
            && amplitude >= self.detection_threshold * strongest
            && amplitude >= self.min_snr * noise)
            .then_some(bin)
    }

    /// Apply temporal coherence filtering to validate peak detections
    ///
    /// This method maintains a history of recent peak detections and only accepts
    /// a peak as valid if it appears consistently over multiple analysis windows.
    ///
    /// # Arguments
    ///
    /// * `detected_peak` - Optional (frequency, amplitude) of current detection
    ///
    /// # Returns
    ///
    /// Validated peak frequency if coherence threshold is met
    fn apply_coherence_filter(&mut self, detected_peak: Option<(f32, f32)>) -> Option<f32> {
        // Add current detection to history
        self.peak_history
            .push_back(detected_peak.map(|(freq, _)| freq));

        // Limit history size
        while self.peak_history.len() > self.coherence_threshold * 2 {
            self.peak_history.pop_front();
        }

        // Check for coherent detections
        if self.peak_history.len() >= self.coherence_threshold {
            let recent_detections: Vec<f32> = self
                .peak_history
                .iter()
                .rev()
                .take(self.coherence_threshold)
                .filter_map(|&freq| freq)
                .collect();

            if recent_detections.len() >= self.coherence_threshold {
                // Calculate average frequency and check for consistency
                let avg_frequency =
                    recent_detections.iter().sum::<f32>() / recent_detections.len() as f32;
                let max_deviation = recent_detections
                    .iter()
                    .map(|&freq| (freq - avg_frequency).abs())
                    .fold(0.0f32, f32::max);

                // Accept if deviation is small relative to frequency
                if max_deviation < avg_frequency * 0.05 {
                    // 5% tolerance
                    return Some(avg_frequency);
                }
            }
        }

        None
    }

    /// Apply moving average smoothing to stabilize frequency tracking
    ///
    /// # Arguments
    ///
    /// * `new_frequency` - Newly detected peak frequency
    ///
    /// # Returns
    ///
    /// Smoothed frequency value
    fn apply_smoothing(&mut self, new_frequency: f32) -> f32 {
        match self.smoothed_frequency {
            Some(current) => {
                let smoothed =
                    current * self.smoothing_factor + new_frequency * (1.0 - self.smoothing_factor);
                self.smoothed_frequency = Some(smoothed);
                smoothed
            }
            None => {
                self.smoothed_frequency = Some(new_frequency);
                new_frequency
            }
        }
    }

    /// Fault of the FFT window, if any of its samples cannot be trusted
    ///
    /// A bad frame stays in the window until enough good samples have replaced it: the fault lasts
    /// as long, and not only during the bad frame.
    ///
    /// # Arguments
    ///
    /// * `samples` - the frame just added to the window
    fn window_fault(&mut self, samples: &[f32]) -> Option<MeasurementStatus> {
        // Absent outside a graph: a node used alone only sees the processed signal.
        let level = update_state(&self.shared_state, |state| state.input_level).flatten();
        let fault = if samples.iter().any(|x| !x.is_finite()) {
            Some(MeasurementStatus::InvalidSamples)
        } else {
            match level {
                Some(l) if l.peak >= self.saturation_level => Some(MeasurementStatus::Saturated),
                Some(l) if l.silent => Some(MeasurementStatus::SilentInput),
                _ => None,
            }
        };
        self.fault = match (fault, self.fault) {
            (Some(status), _) => Some((status, self.fft_size)),
            (None, Some((status, left))) if left > samples.len() => {
                Some((status, left - samples.len()))
            }
            _ => None,
        };
        self.fault.map(|(status, _)| status)
    }

    /// Publish a validated line
    ///
    /// # Arguments
    ///
    /// * `frequency` - frequency in Hz
    /// * `amplitude` - linear amplitude (1.0 = full scale)
    /// * `at` - instant at which the frame was recorded
    fn publish_peak(&mut self, frequency: f32, amplitude: f32, at: SystemTime) {
        self.misses = 0;
        // Limit the display to avoid flooding the logs
        if self.processing_count % 100 == 0 {
            info!(
                "Peak finder '{}': peak at {:.2} Hz, amplitude {:.3e} ({:.2} dB)",
                self.id,
                frequency,
                amplitude,
                amplitude_to_db(amplitude)
            );
        }
        self.last_detection_time = Some(at);
        self.publish(PeakResult {
            frequency,
            amplitude,
            concentration_ppm: None, // Written by the concentration node
            status: MeasurementStatus::Valid,
            timestamp: at,
            coherence_score: 1.0, // The coherence filter accepts or refuses: there is no degree
            processing_metadata: std::collections::HashMap::new(),
        });
    }

    /// Publish the absence of a measurement
    ///
    /// The previous value must not stay: a reader could not know that it is out of date. The history
    /// is erased as well, so that the next line is judged and smoothed on its own.
    fn publish_fault(&mut self, status: MeasurementStatus, at: SystemTime) {
        self.peak_history.clear();
        self.smoothed_frequency = None;
        self.misses = 0;
        self.publish(PeakResult::without_value(status, at));
    }

    /// Write a result in the shared state and log the changes of status
    fn publish(&mut self, result: PeakResult) {
        let status = result.status;
        if self.last_status != Some(status) {
            if status.is_usable() {
                info!("Peak finder '{}': measurement available", self.id);
            } else {
                warn!("Peak finder '{}': no measurement ({})", self.id, status);
            }
            self.last_status = Some(status);
        }
        let id = self.id.clone();
        if update_state(&self.shared_state, |s| s.update_peak_result(id, result)).is_none() {
            // The previous result stays, with its own date: it will be seen as out of date if this
            // lasts.
            warn!(
                "Peak finder '{}': shared state busy, result lost ({})",
                self.id, status
            );
        }
    }
}

/// Median amplitude of the bins around a line, used as the level of the noise
///
/// The median ignores the few bins of another gas line or of a harmonic, which a mean would take for
/// noise.
///
/// # Arguments
///
/// * `amplitudes` - whole spectrum
/// * `range` - search range; it is widened when it holds too few bins
/// * `line` - bin of the line, excluded with its neighbours
fn noise_floor(amplitudes: &[f32], range: std::ops::RangeInclusive<usize>, line: usize) -> f32 {
    let (mut low, mut high) = (*range.start(), *range.end());
    let last = amplitudes.len() - 1;
    // The line itself takes 2 * LINE_HALF_WIDTH + 1 bins of this width.
    let wanted = MIN_NOISE_BINS + 2 * LINE_HALF_WIDTH + 1;
    while high - low + 1 < wanted && (low > 1 || high < last) {
        low = low.saturating_sub(1).max(1);
        high = (high + 1).min(last);
    }
    let mut noise: Vec<f32> = (low..=high)
        .filter(|k| k.abs_diff(line) > LINE_HALF_WIDTH)
        .map(|k| amplitudes[k])
        .collect();
    if noise.is_empty() {
        return 0.0; // Spectrum of a few bins: there is nothing to compare with
    }
    let middle = noise.len() / 2;
    *noise.select_nth_unstable_by(middle, f32::total_cmp).1
}

/// Position and amplitude of a sine wave located between two bins of a Hann-windowed spectrum
///
/// Read on the highest bin, the frequency would move by steps of one bin (12 Hz for 4096 points at
/// 48 kHz) and the amplitude would drop by up to 15 % halfway between two bins. A drift of the
/// resonance would then look like a change of the gas. The ratio of the two highest bins gives the
/// exact position for this window.
///
/// # Arguments
///
/// * `amplitudes` - spectrum
/// * `bin` - local maximum, neither the first nor the last bin
///
/// # Returns
///
/// `(position in bins, amplitude)`
fn interpolate_hann(amplitudes: &[f32], bin: usize) -> (f32, f32) {
    let (before, top, after) = (amplitudes[bin - 1], amplitudes[bin], amplitudes[bin + 1]);
    let ratio = before.max(after) / top;
    // Noise can move the ratio out of its theoretical range: the line stays within half a bin.
    let offset = ((2.0 * ratio - 1.0) / (ratio + 1.0)).clamp(0.0, 0.5);
    let x = std::f32::consts::PI * offset;
    // Inverse of the attenuation of the window at this offset. sin(x)/x tends to 1 at x = 0.
    let gain = if offset < 1e-4 {
        1.0
    } else {
        x / x.sin() * (1.0 - offset * offset)
    };
    let side = if after >= before { 1.0 } else { -1.0 };
    (bin as f32 + side * offset, top * gain)
}

impl ProcessingNode for PeakFinderNode {
    /// Process input data while performing spectral analysis
    ///
    /// This method implements the pass-through behavior characteristic of ComputingNodes:
    /// the input data is returned unchanged while spectral analysis is performed in parallel.
    /// Peak detection results are stored in the shared state for access by other nodes.
    ///
    /// # Arguments
    ///
    /// * `input` - Input audio data to analyze
    ///
    /// # Returns
    ///
    /// The same input data unchanged, allowing it to flow to the next node
    fn process(&mut self, input: ProcessingData) -> Result<ProcessingData> {
        self.processing_count += 1;

        // Channel A only: a graph with two microphones subtracts them before this node.
        let (samples, sample_rate) = match &input {
            ProcessingData::AudioFrame(frame) => (&frame.channel_a, frame.sample_rate),
            ProcessingData::SingleChannel {
                samples,
                sample_rate,
                ..
            } => (samples, *sample_rate),
            ProcessingData::DualChannel {
                channel_a,
                sample_rate,
                ..
            } => (channel_a, *sample_rate),
            // For non-audio data, pass through without analysis
            _ => return Ok(input),
        };
        if sample_rate != self.sample_rate {
            self.sample_rate = sample_rate;
            self.frequency_max = self.frequency_max.min(sample_rate as f32 / 2.0);
            // A window made of two rates would have no meaning.
            self.sample_buffer.clear();
        }

        // Keep the newest samples only: the result must describe the frame that dates it.
        self.sample_buffer.extend(samples);
        let excess = self.sample_buffer.len().saturating_sub(self.fft_size);
        self.sample_buffer.drain(..excess);

        let at = recorded_at(&input);
        if let Some(fault) = self.window_fault(samples) {
            self.publish_fault(fault, at);
            return Ok(input);
        }
        if self.sample_buffer.len() < self.fft_size {
            // Normal for the first frames: there is nothing to publish yet.
            return Ok(input);
        }

        let peak = self.analyze_spectrum().unwrap_or_else(|e| {
            warn!("Peak finder '{}': {}", self.id, e);
            None
        });
        match (self.apply_coherence_filter(peak), peak) {
            (Some(frequency), Some((_, amplitude))) => {
                let frequency = self.apply_smoothing(frequency);
                self.publish_peak(frequency, amplitude, at);
            }
            _ => {
                // One bad frame is not a fault: the previous result stays for a moment, with its own
                // date. The same number of frames confirms a line and its loss.
                self.misses += 1;
                if self.misses >= self.coherence_threshold {
                    self.publish_fault(MeasurementStatus::NoPeak, at);
                }
            }
        }

        // Return input data unchanged (pass-through behavior)
        Ok(input)
    }

    /// Get the unique identifier for this node
    fn node_id(&self) -> &str {
        &self.id
    }

    /// Get the node type identifier
    fn node_type(&self) -> &str {
        "computing_peak_finder"
    }

    /// Check if this node can accept the given input type
    ///
    /// PeakFinderNode can process any audio data types for analysis
    fn accepts_input(&self, input: &ProcessingData) -> bool {
        matches!(
            input,
            ProcessingData::AudioFrame(_)
                | ProcessingData::SingleChannel { .. }
                | ProcessingData::DualChannel { .. }
        )
    }

    /// Get the expected output type for the given input
    ///
    /// PeakFinderNode is a pass-through node, so output type matches input type
    fn output_type(&self, input: &ProcessingData) -> Option<String> {
        match input {
            ProcessingData::AudioFrame(_) => Some("AudioFrame".to_string()),
            ProcessingData::SingleChannel { .. } => Some("SingleChannel".to_string()),
            ProcessingData::DualChannel { .. } => Some("DualChannel".to_string()),
            ProcessingData::PhotoacousticResult { .. } => Some("PhotoacousticResult".to_string()),
        }
    }

    /// Reset internal state
    ///
    /// Clears all buffers and resets detection state
    fn reset(&mut self) {
        self.sample_buffer.clear();
        self.peak_history.clear();
        self.smoothed_frequency = None;
        self.misses = 0;
        self.fault = None;
        self.last_status = None;
        self.processing_count = 0;
        self.last_detection_time = None;

        // The result of this node is removed too: after a reset nothing has been measured.
        let cleared = update_state(&self.shared_state, |state| {
            state.peak_results.remove(&self.id);
            state.peak_frequency = None;
            state.peak_amplitude = None;
            state.last_update = SystemTime::now();
        });
        if cleared.is_none() {
            warn!("Peak finder '{}': shared state busy, not reset", self.id);
        }
    }

    /// Clone the node for graph reconfiguration
    fn clone_node(&self) -> Box<dyn ProcessingNode> {
        // The clone replaces this node in the graph: it must write to the same shared state.
        let mut clone = PeakFinderNode::new_with_shared_state(
            self.id.clone(),
            Some(Arc::clone(&self.shared_state)),
        )
        .with_detection_threshold(self.detection_threshold)
        .with_min_snr(self.min_snr)
        .with_saturation_level(self.saturation_level)
        .with_fft_size(self.fft_size)
        .with_sample_rate(self.sample_rate)
        .with_frequency_range(self.frequency_min, self.frequency_max)
        .with_smoothing_factor(self.smoothing_factor);
        clone.coherence_threshold = self.coherence_threshold;
        Box::new(clone)
    }

    /// Check if this node supports hot-reload configuration updates
    fn supports_hot_reload(&self) -> bool {
        true // PeakFinderNode supports dynamic configuration updates
    }

    /// Update configuration parameters dynamically
    ///
    /// Supports updating:
    /// - `detection_threshold`: Peak detection threshold (0.0 to 1.0)
    /// - `min_snr`: Minimum ratio between the line and the noise (at least 1)
    /// - `saturation_level`: Highest accepted input level (0.1 to 1.0)
    /// - `frequency_min`: Lower frequency bound (Hz)
    /// - `frequency_max`: Upper frequency bound (Hz)
    /// - `fft_size`: FFT window size (must be power of 2)
    /// - `smoothing_factor`: Moving average smoothing (0.0 to 1.0)
    /// - `coherence_threshold`: Number of consecutive detections required
    ///
    /// # Arguments
    ///
    /// * `parameters` - JSON object containing parameter updates
    ///
    /// # Returns
    ///
    /// Result indicating success and whether any parameters were changed
    fn update_config(&mut self, parameters: &serde_json::Value) -> Result<bool> {
        let mut updated = false;

        if let Some(threshold) = parameters.get("detection_threshold") {
            if let Some(t) = threshold.as_f64() {
                let new_threshold = (t as f32).clamp(0.0, 1.0);
                if (new_threshold - self.detection_threshold).abs() > f32::EPSILON {
                    self.detection_threshold = new_threshold;
                    updated = true;
                }
            }
        }

        if let Some(ratio) = parameters.get("min_snr").and_then(|v| v.as_f64()) {
            let new_ratio = (ratio as f32).max(1.0);
            if (new_ratio - self.min_snr).abs() > f32::EPSILON {
                self.min_snr = new_ratio;
                updated = true;
            }
        }

        if let Some(level) = parameters.get("saturation_level").and_then(|v| v.as_f64()) {
            let new_level = (level as f32).clamp(0.1, 1.0);
            if (new_level - self.saturation_level).abs() > f32::EPSILON {
                self.saturation_level = new_level;
                updated = true;
            }
        }

        if let Some(freq_min) = parameters.get("frequency_min") {
            if let Some(f) = freq_min.as_f64() {
                let new_freq = (f as f32).max(0.0);
                if (new_freq - self.frequency_min).abs() > f32::EPSILON {
                    self.frequency_min = new_freq;
                    updated = true;
                }
            }
        }

        if let Some(freq_max) = parameters.get("frequency_max") {
            if let Some(f) = freq_max.as_f64() {
                let new_freq = (f as f32).min(self.sample_rate as f32 / 2.0);
                if (new_freq - self.frequency_max).abs() > f32::EPSILON {
                    self.frequency_max = new_freq;
                    updated = true;
                }
            }
        }

        if let Some(fft_size) = parameters.get("fft_size") {
            if let Some(size) = fft_size.as_u64() {
                let new_size = size as usize;
                if new_size.is_power_of_two() && new_size >= 64 && new_size != self.fft_size {
                    self.fft_size = new_size;
                    self.fft = Some(self.fft_planner.plan_fft_forward(new_size));
                    self.sample_buffer = VecDeque::with_capacity(new_size * 2);
                    updated = true;
                }
            }
        }

        if let Some(smoothing) = parameters.get("smoothing_factor") {
            if let Some(s) = smoothing.as_f64() {
                let new_smoothing = (s as f32).clamp(0.0, 1.0);
                if (new_smoothing - self.smoothing_factor).abs() > f32::EPSILON {
                    self.smoothing_factor = new_smoothing;
                    updated = true;
                }
            }
        }

        if let Some(coherence) = parameters.get("coherence_threshold") {
            if let Some(c) = coherence.as_u64() {
                let new_coherence = (c as usize).max(1);
                if new_coherence != self.coherence_threshold {
                    self.coherence_threshold = new_coherence;
                    updated = true;
                }
            }
        }

        Ok(updated)
    }

    /// Set the shared computing state for this node
    ///
    /// For PeakFinderNode, this replaces the internal shared state with the provided one,
    /// allowing the node to write its results to a graph-wide shared state.
    fn set_shared_computing_state(&mut self, shared_state: Option<SharedComputingState>) {
        if let Some(state) = shared_state {
            self.shared_state = state;
        }
    }

    /// Get the shared computing state for this node
    ///
    /// Returns the current shared computing state that contains peak detection results
    fn get_shared_computing_state(&self) -> Option<SharedComputingState> {
        Some(self.shared_state.clone())
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processing::ProcessingData;
    use std::f32::consts::PI;

    /// Helper function to generate a sine wave
    fn generate_sine_wave(
        frequency: f32,
        sample_rate: u32,
        duration_sec: f32,
        amplitude: f32,
    ) -> Vec<f32> {
        let num_samples = (sample_rate as f32 * duration_sec) as usize;
        let mut signal = Vec::with_capacity(num_samples);

        for i in 0..num_samples {
            let t = i as f32 / sample_rate as f32;
            let sample = amplitude * (2.0 * PI * frequency * t).sin();
            signal.push(sample);
        }

        signal
    }

    /// Helper function to generate composite signal with multiple frequencies
    fn generate_composite_signal(
        frequencies: &[(f32, f32)],
        sample_rate: u32,
        duration_sec: f32,
    ) -> Vec<f32> {
        let num_samples = (sample_rate as f32 * duration_sec) as usize;
        let mut signal = vec![0.0; num_samples];

        for &(freq, amplitude) in frequencies {
            let sine_wave = generate_sine_wave(freq, sample_rate, duration_sec, amplitude);
            for (i, &sample) in sine_wave.iter().enumerate() {
                if i < signal.len() {
                    signal[i] += sample;
                }
            }
        }

        signal
    }

    #[test]
    fn test_peak_finder_creation() {
        let peak_finder = PeakFinderNode::new("test_peak_finder".to_string());

        assert_eq!(peak_finder.node_id(), "test_peak_finder");
        assert_eq!(peak_finder.node_type(), "computing_peak_finder");
        assert_eq!(peak_finder.detection_threshold, 0.1);
        assert_eq!(peak_finder.frequency_min, 20.0);
        assert_eq!(peak_finder.frequency_max, 20000.0);
        assert_eq!(peak_finder.fft_size, 2048);
        assert_eq!(peak_finder.sample_rate, 48000);
        assert_eq!(peak_finder.smoothing_factor, 0.7);
        assert_eq!(peak_finder.coherence_threshold, 3);
    }

    #[test]
    fn test_peak_finder_builder_pattern() {
        let peak_finder = PeakFinderNode::new("test".to_string())
            .with_detection_threshold(0.2)
            .with_frequency_range(100.0, 2000.0)
            .with_fft_size(1024)
            .with_sample_rate(44100)
            .with_smoothing_factor(0.5);

        assert_eq!(peak_finder.detection_threshold, 0.2);
        assert_eq!(peak_finder.frequency_min, 100.0);
        assert_eq!(peak_finder.frequency_max, 2000.0);
        assert_eq!(peak_finder.fft_size, 1024);
        assert_eq!(peak_finder.sample_rate, 44100);
        assert_eq!(peak_finder.smoothing_factor, 0.5);
    }

    #[test]
    fn test_peak_finder_parameter_validation() {
        let peak_finder = PeakFinderNode::new("test".to_string())
            .with_detection_threshold(-0.5) // Should be clamped to 0.0
            .with_detection_threshold(1.5) // Should be clamped to 1.0
            .with_smoothing_factor(-0.1) // Should be clamped to 0.0
            .with_smoothing_factor(1.1); // Should be clamped to 1.0

        assert_eq!(peak_finder.detection_threshold, 1.0);
        assert_eq!(peak_finder.smoothing_factor, 1.0);
    }

    #[test]
    fn test_peak_finder_fft_size_validation() {
        // Valid power of 2
        let peak_finder1 = PeakFinderNode::new("test1".to_string()).with_fft_size(512);
        assert_eq!(peak_finder1.fft_size, 512);

        // Invalid size (not power of 2) - should keep default
        let peak_finder2 = PeakFinderNode::new("test2".to_string()).with_fft_size(1000);
        assert_eq!(peak_finder2.fft_size, 2048); // Default unchanged

        // Too small - should keep default
        let peak_finder3 = PeakFinderNode::new("test3".to_string()).with_fft_size(32);
        assert_eq!(peak_finder3.fft_size, 2048); // Default unchanged
    }

    #[test]
    fn test_peak_finder_pass_through_behavior() {
        use crate::acquisition::AudioFrame;

        let mut peak_finder = PeakFinderNode::new("test".to_string());

        let audio_frame = AudioFrame {
            channel_a: vec![0.1, 0.2, 0.3, 0.4],
            channel_b: vec![0.05, 0.15, 0.25, 0.35],
            extra_channels: vec![],
            sample_rate: 48000,
            timestamp: 1000,
            frame_number: 1,
        };

        let input_data = ProcessingData::AudioFrame(audio_frame.clone());
        let output_data = peak_finder.process(input_data.clone()).unwrap();

        // Data should pass through unchanged
        match (&input_data, &output_data) {
            (ProcessingData::AudioFrame(in_frame), ProcessingData::AudioFrame(out_frame)) => {
                assert_eq!(in_frame.channel_a, out_frame.channel_a);
                assert_eq!(in_frame.channel_b, out_frame.channel_b);
                assert_eq!(in_frame.sample_rate, out_frame.sample_rate);
                assert_eq!(in_frame.timestamp, out_frame.timestamp);
                assert_eq!(in_frame.frame_number, out_frame.frame_number);
            }
            _ => panic!("Data type should be preserved"),
        }
    }

    #[test]
    fn test_peak_finder_single_frequency_detection() {
        use crate::acquisition::AudioFrame;

        let mut peak_finder = PeakFinderNode::new("test".to_string())
            .with_detection_threshold(0.1)
            .with_frequency_range(900.0, 1100.0)
            .with_fft_size(2048)
            .with_smoothing_factor(0.0) // No smoothing for precise testing
            .with_sample_rate(48000);

        // Generate a strong 1kHz signal
        let test_frequency = 1000.0;
        let signal = generate_sine_wave(test_frequency, 48000, 0.1, 1.0);

        let audio_frame = AudioFrame {
            channel_a: signal,
            channel_b: vec![],
            extra_channels: vec![],
            sample_rate: 48000,
            timestamp: 1000,
            frame_number: 1,
        };

        let input_data = ProcessingData::AudioFrame(audio_frame);

        // Process several times to trigger coherence validation
        for _ in 0..5 {
            let _output = peak_finder.process(input_data.clone()).unwrap();
        }

        // Check if peak was detected in shared state
        let shared_state = peak_finder.get_shared_state();
        let state = shared_state.try_read().unwrap();

        // The bins are 23 Hz apart: only the interpolation reaches this accuracy.
        let peak = state.get_peak_result("test").expect("a peak");
        assert!(
            (peak.frequency - test_frequency).abs() < 1.0,
            "{} Hz",
            peak.frequency
        );
        assert!((peak.amplitude - 1.0).abs() < 0.01, "{}", peak.amplitude);
        assert_eq!(state.peak_frequency, Some(peak.frequency));
    }

    #[test]
    fn test_peak_finder_no_detection_below_threshold() {
        use crate::acquisition::AudioFrame;

        let mut peak_finder = PeakFinderNode::new("test".to_string())
            .with_detection_threshold(0.8) // High threshold
            .with_frequency_range(900.0, 1100.0);

        // A weak line in the range next to a strong one outside: 10 % of it, below the 80 % asked
        let signal = generate_composite_signal(&[(1000.0, 0.1), (5000.0, 1.0)], 48000, 0.1);

        let audio_frame = AudioFrame {
            channel_a: signal,
            channel_b: vec![],
            extra_channels: vec![],
            sample_rate: 48000,
            timestamp: 1000,
            frame_number: 1,
        };

        let input_data = ProcessingData::AudioFrame(audio_frame);

        // Process several times
        for _ in 0..5 {
            let _output = peak_finder.process(input_data.clone()).unwrap();
        }

        // Should not detect anything due to high threshold
        let shared_state = peak_finder.get_shared_state();
        let state = shared_state.try_read().unwrap();

        assert_eq!(state.peak_frequency, None);
        assert_eq!(
            state.get_peak_result("test").map(|p| p.status),
            Some(MeasurementStatus::NoPeak)
        );
    }

    #[test]
    fn test_peak_finder_frequency_range_filtering() {
        use crate::acquisition::AudioFrame;

        let mut peak_finder = PeakFinderNode::new("test".to_string())
            .with_detection_threshold(0.1)
            .with_frequency_range(1900.0, 2100.0); // Only allow 2kHz range

        // Generate 1kHz signal (outside range)
        let signal = generate_sine_wave(1000.0, 48000, 0.1, 1.0);

        let audio_frame = AudioFrame {
            channel_a: signal,
            channel_b: vec![],
            extra_channels: vec![],
            sample_rate: 48000,
            timestamp: 1000,
            frame_number: 1,
        };

        let input_data = ProcessingData::AudioFrame(audio_frame);

        // Process several times
        for _ in 0..5 {
            let _output = peak_finder.process(input_data.clone()).unwrap();
        }

        // Should not detect 1kHz peak as it's outside the allowed range
        let shared_state = peak_finder.get_shared_state();
        let state = shared_state.try_read().unwrap();

        // Nothing at all: the edge of the range, raised by the strong line, is not a peak
        assert_eq!(state.peak_frequency, None);
    }

    #[test]
    fn test_peak_finder_composite_signal() {
        use crate::acquisition::AudioFrame;

        let mut peak_finder = PeakFinderNode::new("test".to_string())
            .with_detection_threshold(0.3)
            .with_frequency_range(950.0, 1050.0);

        // Generate composite signal with dominant 1kHz component
        let frequencies = [(500.0, 0.2), (1000.0, 1.0), (2000.0, 0.3)];
        let signal = generate_composite_signal(&frequencies, 48000, 0.1);

        let audio_frame = AudioFrame {
            channel_a: signal,
            channel_b: vec![],
            extra_channels: vec![],
            sample_rate: 48000,
            timestamp: 1000,
            frame_number: 1,
        };

        let input_data = ProcessingData::AudioFrame(audio_frame);

        // Process several times for coherence
        for _ in 0..5 {
            let _output = peak_finder.process(input_data.clone()).unwrap();
        }

        let shared_state = peak_finder.get_shared_state();
        let state = shared_state.try_read().unwrap();

        // Should detect the 1kHz component (strongest in allowed range)
        let detected_freq = state.peak_frequency.expect("a peak");
        assert!((detected_freq - 1000.0).abs() < 1.0, "{detected_freq} Hz");
    }

    #[test]
    fn test_peak_finder_config_update() {
        let mut peak_finder = PeakFinderNode::new("test".to_string());

        let config = serde_json::json!({
            "detection_threshold": 0.3,
            "frequency_min": 500.0,
            "frequency_max": 1500.0,
            "fft_size": 1024,
            "smoothing_factor": 0.9,
            "coherence_threshold": 5
        });

        let updated = peak_finder.update_config(&config).unwrap();
        assert!(updated);

        assert_eq!(peak_finder.detection_threshold, 0.3);
        assert_eq!(peak_finder.frequency_min, 500.0);
        assert_eq!(peak_finder.frequency_max, 1500.0);
        assert_eq!(peak_finder.fft_size, 1024);
        assert_eq!(peak_finder.smoothing_factor, 0.9);
        assert_eq!(peak_finder.coherence_threshold, 5);
    }

    #[test]
    fn test_peak_finder_invalid_config() {
        let mut peak_finder = PeakFinderNode::new("test".to_string());

        let config = serde_json::json!({
            "detection_threshold": "invalid",
            "fft_size": 1000, // Not power of 2
            "frequency_min": -100.0, // Should be clamped
            "smoothing_factor": 2.0 // Should be clamped
        });

        let updated = peak_finder.update_config(&config).unwrap();

        // Some parameters might be updated (those that can be validated and clamped)
        // Invalid FFT size should be ignored
        assert_eq!(peak_finder.fft_size, 2048); // Should remain default
        assert_eq!(peak_finder.frequency_min, 0.0); // Should be clamped
        assert_eq!(peak_finder.smoothing_factor, 1.0); // Should be clamped
    }

    #[test]
    fn test_peak_finder_processing_counts() {
        use crate::acquisition::AudioFrame;

        let mut peak_finder = PeakFinderNode::new("test".to_string());

        let signal = generate_sine_wave(1000.0, 48000, 0.05, 1.0);
        let audio_frame = AudioFrame {
            channel_a: signal,
            channel_b: vec![],
            extra_channels: vec![],
            sample_rate: 48000,
            timestamp: 1000,
            frame_number: 1,
        };

        let input_data = ProcessingData::AudioFrame(audio_frame);

        // Initial state
        assert_eq!(peak_finder.processing_count, 0);

        // Process once
        let _output = peak_finder.process(input_data.clone()).unwrap();
        assert_eq!(peak_finder.processing_count, 1);

        // Process again
        let _output = peak_finder.process(input_data).unwrap();
        assert_eq!(peak_finder.processing_count, 2);

        // Verify other internal state
        assert!(peak_finder.sample_buffer.len() > 0);
        assert_eq!(peak_finder.fft_size, 2048);
        assert_eq!(peak_finder.sample_rate, 48000);
        assert_eq!(peak_finder.frequency_min, 20.0);
        assert_eq!(peak_finder.frequency_max, 20000.0);
        assert_eq!(peak_finder.detection_threshold, 0.1);
        assert_eq!(peak_finder.smoothing_factor, 0.7);
        assert_eq!(peak_finder.coherence_threshold, 3);
    }

    #[test]
    fn test_peak_finder_non_audio_data_passthrough() {
        let mut peak_finder = PeakFinderNode::new("test".to_string());

        // Test with photoacoustic result data (non-audio)
        let input_data = ProcessingData::PhotoacousticResult {
            signal: vec![0.1, 0.2, 0.3],
            metadata: ProcessingMetadata {
                original_frame_number: 1,
                original_timestamp: 1000,
                sample_rate: 48000,
                processing_steps: vec!["test".to_string()],
                processing_latency_us: 100,
            },
        };
        let output_data = peak_finder.process(input_data.clone()).unwrap();

        // Should pass through unchanged
        match (&input_data, &output_data) {
            (
                ProcessingData::PhotoacousticResult { .. },
                ProcessingData::PhotoacousticResult { .. },
            ) => {
                assert!(true); // Correct passthrough
            }
            _ => panic!("Non-audio data should pass through unchanged"),
        }
    }

    #[test]
    fn test_peak_finder_sample_rate_adaptation() {
        use crate::acquisition::AudioFrame;

        let mut peak_finder = PeakFinderNode::new("test".to_string()).with_sample_rate(48000);

        assert_eq!(peak_finder.sample_rate, 48000);

        // Process data with different sample rate
        let signal = generate_sine_wave(1000.0, 44100, 0.05, 1.0);
        let audio_frame = AudioFrame {
            channel_a: signal,
            channel_b: vec![],
            extra_channels: vec![],
            sample_rate: 44100, // Different sample rate
            timestamp: 1000,
            frame_number: 1,
        };

        let input_data = ProcessingData::AudioFrame(audio_frame);

        let _output = peak_finder.process(input_data).unwrap();

        // Sample rate should be updated
        assert_eq!(peak_finder.sample_rate, 44100);
    }
}

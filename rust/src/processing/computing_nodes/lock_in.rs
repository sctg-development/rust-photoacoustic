// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Synchronous detection (lock-in) of the photoacoustic signal.
//!
//! # Why
//!
//! The peak finder looks for *any* line that stands out of the noise. A weak signal is invisible to
//! it, and without gas it has nothing to publish. The laser driver however gives a signal in phase
//! with the light (`MOD_SYNC`). Recorded with the microphones, it tells exactly where the signal is,
//! in frequency and in phase, so this node can:
//!
//! - average for seconds what is in phase with the light, while the noise cancels itself out;
//! - measure zero: without gas it publishes a value close to 0, positive or negative.
//!
//! # The reference must come from the same converter
//!
//! Two sound cards never have the same clock. With 50 ppm of difference, a 2 kHz signal turns by
//! half a turn in 5 s and the average is lost. The reference is therefore a channel of the *same*
//! frame as the microphones; there is no setting for a frequency computed elsewhere.
//!
//! # Algorithm
//!
//! For each frame: the frequency is measured on the reference, both signals are multiplied by the
//! same oscillator and averaged over a whole number of periods, then the phase of the reference is
//! removed. What remains is a complex number that no longer depends on the instant at which the frame
//! starts. These numbers are averaged over [`averaging_seconds`](LockInNode::with_averaging): a lost
//! frame costs a little noise and never the phase.
//!
//! # Phase
//!
//! Without `phase_degrees` the node publishes the *modulus* of the average. It is never negative, so
//! noise alone gives a small positive value. This mode serves to read the phase of the instrument, on
//! a gas of known concentration. Once this phase is set, the node publishes the part of the signal
//! that is in phase: it is zero on average without gas, which is what a calibration needs.
//!
//! The phase includes the delays of the microphones and of the electronics, so it belongs to one
//! instrument and one modulation frequency. A reference made of samples (and not of an analog signal
//! filtered by the converter) also has edges known to one sample only: when the sample rate is an
//! exact multiple of the modulation frequency, this shifts the phase by half a sample, 7.5 degrees
//! at 2 kHz and 48 kHz. The shift is constant, thus included in the measured phase.
//!
//! # Example
//!
//! ```
//! use rust_photoacoustic::acquisition::AudioFrame;
//! use rust_photoacoustic::processing::computing_nodes::LockInNode;
//! use rust_photoacoustic::processing::{ProcessingData, ProcessingNode};
//!
//! let wave = |n: usize| (std::f32::consts::TAU * 2000.0 * n as f32 / 48_000.0).sin();
//! // A line of 1 % of full scale, and the square wave of the laser driver on the third channel.
//! let microphone: Vec<f32> = (0..4096).map(|n| 0.01 * wave(n)).collect();
//! let reference: Vec<f32> = (0..4096).map(|n| 0.3 * wave(n).signum()).collect();
//! let frame = AudioFrame::from_channels(vec![microphone.clone(), microphone, reference], 48_000, 1);
//!
//! let mut node = LockInNode::new("lock_in".to_string()).with_averaging(0.1);
//! node.process(ProcessingData::AudioFrame(frame)).unwrap();
//!
//! let state = node.get_shared_computing_state().unwrap();
//! let amplitude = state.try_read().unwrap().peak_results["lock_in"].amplitude;
//! assert!((amplitude - 0.01).abs() < 1e-4);
//! ```

use super::{
    recorded_at, update_state, ComputingSharedData, MeasurementStatus, PeakResult,
    SharedComputingState,
};
use crate::processing::{ProcessingData, ProcessingNode};
use anyhow::{ensure, Result};
use log::{info, warn};
use num_complex::Complex64;
use std::collections::{HashMap, VecDeque};
use std::f64::consts::{PI, TAU};
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::RwLock;

/// Highest harmonic accepted. The light has no useful content above, and the microphones neither.
pub const MAX_HARMONIC: u32 = 4;

/// Reference below this RMS level (fraction of full scale): cable unplugged.
const MIN_REFERENCE_RMS: f64 = 1e-3;

/// Part of the power of the reference that must be at its fundamental frequency. A square wave has
/// 81 % and a sine wave 100 %. Noise, or a microphone connected by mistake, has much less.
const MIN_REFERENCE_PURITY: f64 = 0.6;

/// Fewest periods of the reference in a frame. With less, its frequency is not known well enough.
const MIN_PERIODS: usize = 8;

/// Highest usable frequency, in cycles per sample. The filter of the converters starts just above.
const MAX_RELATIVE_FREQUENCY: f64 = 0.45;

/// Relative change of frequency after which the old frames describe another measurement.
const FREQUENCY_JUMP: f64 = 0.01;

/// Result of the synchronous detection on one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Demodulated {
    /// Signal relative to the reference: modulus = linear amplitude, argument = phase in radians.
    ///
    /// The phase is zero when the signal is `sin(harmonic * x)` while the reference rises through its
    /// mean value at `x = 0`.
    pub vector: Complex64,
    /// Frequency of the reference, in cycles per sample.
    pub frequency: f64,
}

/// Correlation of `samples` with the oscillator `exp(-2 i pi frequency n)`, mean value removed.
///
/// The mean is removed because the average does not cover exactly a whole number of periods: a large
/// offset would otherwise leak into a small signal.
fn correlate(samples: &[f32], frequency: f64) -> Complex64 {
    let count = samples.len() as f64;
    let mean = samples.iter().map(|x| f64::from(*x)).sum::<f64>() / count;
    let sum: Complex64 = samples
        .iter()
        .enumerate()
        .map(|(n, x)| Complex64::from_polar(f64::from(*x) - mean, -TAU * frequency * n as f64))
        .sum();
    sum / count
}

/// Measures the frequency of the reference, in cycles per sample.
///
/// The rising edges give a first value. It is wrong by a fraction of a sample over the whole frame,
/// so the rotation of the phase between the two halves of the frame corrects it.
///
/// # Returns
///
/// `None` when the reference has fewer than [`MIN_PERIODS`] periods.
fn reference_frequency(reference: &[f32], mean: f64, rms: f64) -> Option<f64> {
    // Two levels: with a single one, noise would count one edge several times.
    let margin = 0.3 * rms;
    let mut armed = false;
    let mut edges = Vec::new();
    let mut crossing = 0.0;
    for n in 1..reference.len() {
        let (previous, x) = (
            f64::from(reference[n - 1]) - mean,
            f64::from(reference[n]) - mean,
        );
        if previous < 0.0 && x >= 0.0 {
            crossing = (n - 1) as f64 + previous / (previous - x);
        }
        if x < -margin {
            armed = true;
        } else if armed && x > margin {
            armed = false;
            edges.push(crossing);
        }
    }
    if edges.len() <= MIN_PERIODS {
        return None;
    }
    let first = (edges.len() - 1) as f64 / (edges[edges.len() - 1] - edges[0]);

    let half = whole_periods(reference.len() / 2, first);
    let (a, b) = (
        correlate(&reference[..half], first),
        correlate(&reference[half..2 * half], first),
    );
    // Phase gained by the signal on the oscillator from one half to the next. The oscillator starts
    // again from zero in the second half: its own rotation is removed.
    let gained = (b * Complex64::from_polar(1.0, -TAU * first * half as f64) / a).arg();
    Some(first + gained / (TAU * half as f64))
}

/// Largest number of samples, not above `length`, that is the closest to a whole number of periods.
fn whole_periods(length: usize, frequency: f64) -> usize {
    let periods = (length as f64 * frequency).floor();
    ((periods / frequency).round() as usize).min(length)
}

/// Synchronous detection on one frame.
///
/// # Arguments
///
/// * `signal` - microphone, or difference of the two microphones
/// * `reference` - signal in phase with the light, recorded by the same converter: a square or a sine
///   wave of any level
/// * `harmonic` - 1 to detect at the frequency of the reference, 2 at twice this frequency
///
/// # Errors
///
/// * `InvalidSamples` - a sample is not a number
/// * `NoReference` - no usable reference: absent, too weak, not periodic, of another length than the
///   signal, or too fast for the sample rate
pub fn demodulate(
    signal: &[f32],
    reference: &[f32],
    harmonic: u32,
) -> std::result::Result<Demodulated, MeasurementStatus> {
    if signal.iter().chain(reference).any(|x| !x.is_finite()) {
        return Err(MeasurementStatus::InvalidSamples);
    }
    if reference.is_empty() || reference.len() != signal.len() {
        return Err(MeasurementStatus::NoReference);
    }
    let count = reference.len() as f64;
    let mean = reference.iter().map(|x| f64::from(*x)).sum::<f64>() / count;
    let power = reference
        .iter()
        .map(|x| (f64::from(*x) - mean).powi(2))
        .sum::<f64>()
        / count;
    if power.sqrt() < MIN_REFERENCE_RMS {
        return Err(MeasurementStatus::NoReference);
    }
    let frequency = reference_frequency(reference, mean, power.sqrt())
        .filter(|f| *f > 0.0 && f * f64::from(harmonic) < MAX_RELATIVE_FREQUENCY)
        .ok_or(MeasurementStatus::NoReference)?;

    let used = whole_periods(signal.len(), frequency);
    let carrier = correlate(&reference[..used], frequency);
    // A sine wave of amplitude a has a power of a²/2 and a correlation of modulus a/2.
    if 2.0 * carrier.norm_sqr() < MIN_REFERENCE_PURITY * power {
        return Err(MeasurementStatus::NoReference);
    }
    // sin(x) = (exp(ix) - exp(-ix)) / 2i: the factor i makes the phase of a sine wave equal to x.
    let turn = (Complex64::i() * carrier / carrier.norm()).powu(harmonic);
    let line = correlate(&signal[..used], frequency * f64::from(harmonic));
    Ok(Demodulated {
        vector: 2.0 * Complex64::i() * line * turn.conj(),
        frequency,
    })
}

/// A computing node that measures the signal in phase with the light.
///
/// It publishes the same kind of result as the peak finder, under its own identifier: a concentration
/// node uses either of them, through `computing_peak_finder_id`. The signal is the one that arrives by
/// the connections of the graph (channel A when there are two), usually the difference of the
/// microphones. The reference is read directly at the input of the graph, before any mixer or filter.
///
/// A filter placed before this node is not needed. It also turns the phase: changing it requires a
/// new measurement of `phase_degrees`.
pub struct LockInNode {
    /// Unique identifier for this node
    id: String,
    /// Multiple of the frequency of the reference at which the signal is measured
    harmonic: u32,
    /// Channel of the reference at the input of the graph, counted from 1
    reference_channel: usize,
    /// Duration of the average in seconds
    averaging_seconds: f64,
    /// Phase of the signal of the gas, in degrees; `None` publishes the modulus
    phase_degrees: Option<f64>,
    /// Level of the raw microphones from which the measurement is refused
    saturation_level: f32,

    /// Reference of the current frame, with its frame number
    reference: Option<(u64, Vec<f32>)>,
    /// Last frames, the oldest first. `None` holds the place of a refused frame, so that the
    /// average never reaches further back than `averaging_seconds`
    window: VecDeque<Option<Complex64>>,
    /// Frequency of the reference in the last good frame, in hertz
    frequency: Option<f64>,
    /// Last status, to log its changes only
    last_status: Option<MeasurementStatus>,
    /// Shared state for communicating results to other nodes
    shared_state: SharedComputingState,
}

impl LockInNode {
    /// Creates a node with its own shared state.
    ///
    /// Defaults: first harmonic, reference on channel 3 (the first one after the microphones),
    /// average over 5 s, modulus published, saturation at 80 % of full scale.
    pub fn new(id: String) -> Self {
        Self::new_with_shared_state(id, None)
    }

    /// Creates a node that writes its results in `shared_state`, or in a new state if it is `None`.
    pub fn new_with_shared_state(id: String, shared_state: Option<SharedComputingState>) -> Self {
        Self {
            id,
            harmonic: 1,
            reference_channel: 3,
            averaging_seconds: 5.0,
            phase_degrees: None,
            saturation_level: 0.8,
            reference: None,
            window: VecDeque::new(),
            frequency: None,
            last_status: None,
            shared_state: shared_state
                .unwrap_or_else(|| Arc::new(RwLock::new(ComputingSharedData::default()))),
        }
    }

    /// Sets the duration of the average in seconds.
    ///
    /// The noise decreases with the square root of this duration, and the response to a change of
    /// the gas slows down as much. At least one frame is always used.
    pub fn with_averaging(mut self, seconds: f64) -> Self {
        self.averaging_seconds = seconds.max(0.0);
        self
    }

    /// Sets the harmonic, from 1 to [`MAX_HARMONIC`]; a value out of this range is brought back in it.
    pub fn with_harmonic(mut self, harmonic: u32) -> Self {
        self.harmonic = harmonic.clamp(1, MAX_HARMONIC);
        self
    }

    /// Sets the channel of the reference, counted from 1 as on a sound card.
    ///
    /// Use 2 with a stereo card that records the difference of the microphones and the reference.
    pub fn with_reference_channel(mut self, channel: usize) -> Self {
        self.reference_channel = channel.max(1);
        self
    }

    /// Sets the phase of the signal of the gas in degrees, or `None` to publish the modulus.
    pub fn with_phase(mut self, degrees: Option<f64>) -> Self {
        self.phase_degrees = degrees;
        self
    }

    /// Reads the settings of the configuration file.
    ///
    /// Every setting is optional. Unlike the setters above, a wrong value is refused: a lock-in on the
    /// wrong channel or harmonic would publish a plausible zero.
    ///
    /// # Returns
    ///
    /// True when a setting has changed. The average then starts again.
    ///
    /// # Errors
    ///
    /// When a value has the wrong type or is out of range. No setting is changed in this case.
    pub fn configure(&mut self, parameters: &serde_json::Value) -> Result<bool> {
        let number = |key: &str, min: f64, max: f64| -> Result<Option<f64>> {
            match parameters.get(key) {
                None => Ok(None),
                Some(value) => {
                    let x = value.as_f64().filter(|x| (min..=max).contains(x));
                    ensure!(
                        x.is_some(),
                        "Lock-in node '{}': '{key}' must be a number from {min} to {max}, got {value}",
                        self.id
                    );
                    Ok(x)
                }
            }
        };
        let whole = |key: &str, max: f64| -> Result<Option<f64>> {
            let x = number(key, 1.0, max)?;
            ensure!(
                x.is_none_or(|x| x.fract() == 0.0),
                "Lock-in node '{}': '{key}' must be a whole number",
                self.id
            );
            Ok(x)
        };
        let harmonic = whole("harmonic", f64::from(MAX_HARMONIC))?;
        let channel = whole("reference_channel", 64.0)?;
        let seconds = number("averaging_seconds", 0.0, 3600.0)?;
        let saturation = number("saturation_level", 0.1, 1.0)?;
        // An explicit null goes back to the modulus; an absent key keeps the current setting.
        let phase = match parameters.get("phase_degrees") {
            None => self.phase_degrees,
            Some(serde_json::Value::Null) => None,
            Some(_) => number("phase_degrees", -360.0, 360.0)?,
        };

        let before = self.settings();
        self.harmonic = harmonic.map_or(self.harmonic, |x| x as u32);
        self.reference_channel = channel.map_or(self.reference_channel, |x| x as usize);
        self.averaging_seconds = seconds.unwrap_or(self.averaging_seconds);
        self.saturation_level = saturation.map_or(self.saturation_level, |x| x as f32);
        self.phase_degrees = phase;
        let changed = before != self.settings();
        if changed {
            self.window.clear();
        }
        Ok(changed)
    }

    /// Every setting, to compare them before and after a change.
    fn settings(&self) -> (u32, usize, f64, Option<f64>, f32) {
        (
            self.harmonic,
            self.reference_channel,
            self.averaging_seconds,
            self.phase_degrees,
            self.saturation_level,
        )
    }

    /// Analyses one frame.
    ///
    /// # Errors
    ///
    /// The reason why the frame cannot be used.
    fn analyse(
        &self,
        signal: &[f32],
        reference: &[f32],
    ) -> std::result::Result<Demodulated, MeasurementStatus> {
        // Absent outside a graph: a node used alone only sees the processed signal.
        let level = update_state(&self.shared_state, |state| state.input_level).flatten();
        match level {
            Some(l) if l.peak >= self.saturation_level => Err(MeasurementStatus::Saturated),
            Some(l) if l.silent => Err(MeasurementStatus::SilentInput),
            _ => demodulate(signal, reference, self.harmonic),
        }
    }

    /// Adds a frame to the average and gives the result to publish.
    ///
    /// # Arguments
    ///
    /// * `outcome` - result of the frame
    /// * `length` - its number of samples
    /// * `sample_rate` - samples per second
    /// * `at` - instant at which it was recorded
    fn average(
        &mut self,
        outcome: std::result::Result<Demodulated, MeasurementStatus>,
        length: usize,
        sample_rate: u32,
        at: SystemTime,
    ) -> PeakResult {
        let rate = f64::from(sample_rate);
        if let Ok(frame) = outcome {
            let frequency = frame.frequency * rate;
            let jump = |old: f64| (frequency - old).abs() > FREQUENCY_JUMP * old;
            if self.frequency.is_some_and(jump) {
                // The gain and the phase of the acoustic cell depend on the frequency.
                self.window.clear();
            }
            self.frequency = Some(frequency);
        }
        let wanted = (self.averaging_seconds * rate / length.max(1) as f64)
            .round()
            .max(1.0) as usize;
        self.window.push_back(outcome.ok().map(|f| f.vector));
        while self.window.len() > wanted {
            self.window.pop_front();
        }
        // A fault is told at once, even if the average could still hide it.
        if let Err(status) = outcome {
            return PeakResult::without_value(status, at);
        }

        let good: Vec<Complex64> = self.window.iter().flatten().copied().collect();
        // With less than half of the frames the noise is much higher than the user expects.
        if 2 * good.len() < wanted {
            return PeakResult::without_value(MeasurementStatus::Averaging, at);
        }
        let count = good.len() as f64;
        let mean = good.iter().sum::<Complex64>() / count;
        let amplitude = match self.phase_degrees {
            Some(degrees) => (mean * Complex64::from_polar(1.0, -degrees * PI / 180.0)).re,
            None => mean.norm(),
        };

        let mut details = HashMap::from([
            ("harmonic".to_string(), self.harmonic.to_string()),
            (
                "phase_degrees".to_string(),
                format!("{:.2}", mean.arg().to_degrees()),
            ),
            ("averaged_frames".to_string(), good.len().to_string()),
        ]);
        if good.len() > 1 {
            // Standard error of the mean, for one axis: half of the variance is on each of them.
            let variance =
                good.iter().map(|z| (z - mean).norm_sqr()).sum::<f64>() / (2.0 * (count - 1.0));
            details.insert(
                "noise_amplitude".to_string(),
                format!("{:.3e}", (variance / count).sqrt()),
            );
        }
        let total: f64 = good.iter().map(|z| z.norm()).sum();
        PeakResult {
            frequency: (self.frequency.unwrap_or(f64::NAN) * f64::from(self.harmonic)) as f32,
            amplitude: amplitude as f32,
            concentration_ppm: None, // Written by the concentration node
            status: MeasurementStatus::Valid,
            timestamp: at,
            // 1 when every frame has the same phase, close to 0 when there is only noise.
            coherence_score: if total > 0.0 {
                (mean.norm() * count / total) as f32
            } else {
                0.0
            },
            processing_metadata: details,
        }
    }

    /// Writes a result in the shared state and logs the changes of status.
    fn publish(&mut self, result: PeakResult) {
        let status = result.status;
        if self.last_status != Some(status) {
            if status.is_usable() {
                info!(
                    "Lock-in '{}': measuring at {:.2} Hz",
                    self.id, result.frequency
                );
            } else {
                warn!("Lock-in '{}': no measurement ({})", self.id, status);
            }
            self.last_status = Some(status);
        }
        let id = self.id.clone();
        if update_state(&self.shared_state, |s| s.update_peak_result(id, result)).is_none() {
            // The previous result stays, with its own date: it will be seen as out of date if this
            // lasts.
            warn!(
                "Lock-in '{}': shared state busy, result lost ({})",
                self.id, status
            );
        }
    }
}

impl ProcessingNode for LockInNode {
    /// Keeps the reference of the frame that enters the graph.
    ///
    /// The mixers and the filters only pass the microphones on: the reference would be lost.
    fn observe_graph_input(&mut self, input: &ProcessingData) {
        self.reference = match input {
            ProcessingData::AudioFrame(frame) => frame
                .channel(self.reference_channel)
                .map(|samples| (frame.frame_number, samples.to_vec())),
            _ => None,
        };
    }

    /// Measures the signal and returns the input unchanged.
    fn process(&mut self, input: ProcessingData) -> Result<ProcessingData> {
        if matches!(input, ProcessingData::AudioFrame(_)) {
            // Directly connected to the source, or used without a graph.
            self.observe_graph_input(&input);
        }
        let (signal, sample_rate, number) = match &input {
            ProcessingData::AudioFrame(f) => (&f.channel_a, f.sample_rate, f.frame_number),
            ProcessingData::SingleChannel {
                samples,
                sample_rate,
                frame_number,
                ..
            } => (samples, *sample_rate, *frame_number),
            ProcessingData::DualChannel {
                channel_a,
                sample_rate,
                frame_number,
                ..
            } => (channel_a, *sample_rate, *frame_number),
            // A final result has no samples.
            ProcessingData::PhotoacousticResult { .. } => return Ok(input),
        };
        // `take`: the reference of a frame must never serve for another one.
        let reference = self.reference.take().filter(|(n, _)| *n == number);
        let outcome = match &reference {
            Some((_, samples)) => self.analyse(signal, samples),
            None => Err(MeasurementStatus::NoReference),
        };
        let result = self.average(outcome, signal.len(), sample_rate, recorded_at(&input));
        self.publish(result);
        Ok(input)
    }

    fn node_id(&self) -> &str {
        &self.id
    }

    fn node_type(&self) -> &str {
        "computing_lock_in"
    }

    fn accepts_input(&self, input: &ProcessingData) -> bool {
        !matches!(input, ProcessingData::PhotoacousticResult { .. })
    }

    fn output_type(&self, input: &ProcessingData) -> Option<String> {
        let name = match input {
            ProcessingData::AudioFrame(_) => "AudioFrame",
            ProcessingData::SingleChannel { .. } => "SingleChannel",
            ProcessingData::DualChannel { .. } => "DualChannel",
            ProcessingData::PhotoacousticResult { .. } => "PhotoacousticResult",
        };
        Some(name.to_string())
    }

    /// Forgets the average and removes the published result: nothing has been measured any more.
    fn reset(&mut self) {
        self.window.clear();
        self.reference = None;
        self.frequency = None;
        self.last_status = None;
        let cleared = update_state(&self.shared_state, |state| {
            state.peak_results.remove(&self.id);
            state.peak_frequency = None;
            state.peak_amplitude = None;
        });
        if cleared.is_none() {
            warn!("Lock-in '{}': shared state busy, not reset", self.id);
        }
    }

    /// Copies the settings, not the average. The copy writes in the same shared state.
    fn clone_node(&self) -> Box<dyn ProcessingNode> {
        let mut clone =
            Self::new_with_shared_state(self.id.clone(), Some(Arc::clone(&self.shared_state)))
                .with_averaging(self.averaging_seconds)
                .with_harmonic(self.harmonic)
                .with_reference_channel(self.reference_channel)
                .with_phase(self.phase_degrees);
        clone.saturation_level = self.saturation_level;
        Box::new(clone)
    }

    fn supports_hot_reload(&self) -> bool {
        true
    }

    /// Changes the settings while the graph runs: see [`LockInNode::configure`].
    fn update_config(&mut self, parameters: &serde_json::Value) -> Result<bool> {
        self.configure(parameters)
    }

    fn set_shared_computing_state(&mut self, shared_state: Option<SharedComputingState>) {
        if let Some(state) = shared_state {
            self.shared_state = state;
        }
    }

    fn get_shared_computing_state(&self) -> Option<SharedComputingState> {
        Some(Arc::clone(&self.shared_state))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acquisition::AudioFrame;
    use serde_json::json;

    const RATE: f64 = 48_000.0;
    const LENGTH: usize = 4096;

    /// `amplitude * sin(harmonic * x + phase)`, x being the phase of the light at `frequency`.
    fn line(frequency: f64, start: usize, amplitude: f64, harmonic: f64, phase: f64) -> Vec<f32> {
        (start..start + LENGTH)
            .map(|n| {
                let x = TAU * frequency * n as f64 / RATE;
                (amplitude * (harmonic * x + phase.to_radians()).sin()) as f32
            })
            .collect()
    }

    /// The square wave of the laser driver, with the offset of a logic level.
    fn square(frequency: f64, start: usize) -> Vec<f32> {
        line(frequency, start, 1.0, 1.0, 0.0)
            .iter()
            .map(|x| if *x >= 0.0 { 0.2 } else { 0.0 })
            .collect()
    }

    fn frame(channels: Vec<Vec<f32>>, number: u64) -> ProcessingData {
        ProcessingData::AudioFrame(AudioFrame::from_channels(channels, RATE as u32, number))
    }

    fn result(node: &LockInNode) -> PeakResult {
        node.shared_state.try_read().unwrap().peak_results[&node.id].clone()
    }

    /// Amplitude and phase must not depend on the frequency nor on the instant where a frame starts:
    /// otherwise the average over several frames would destroy the signal.
    #[test]
    fn the_vector_is_the_same_in_every_frame() {
        for frequency in [1003.7, 1999.3, 2012.7, 4321.9] {
            for harmonic in [1, 2] {
                for start in [0, 4096, 1_234_567] {
                    let signal = line(frequency, start, 0.02, f64::from(harmonic), 133.0);
                    let found = demodulate(&signal, &square(frequency, start), harmonic).unwrap();
                    let (modulus, phase) = found.vector.to_polar();
                    // 0.3 Hz is 1/40 turn over the frame: no effect on the amplitude.
                    assert!((found.frequency * RATE - frequency).abs() < 0.3);
                    assert!((modulus - 0.02).abs() < 1e-4, "{frequency} Hz: {modulus}");
                    // A sampled square wave has edges known to one sample, hence a few degrees.
                    let error = (phase.to_degrees() - 133.0).abs();
                    assert!(error < 4.0, "{frequency} Hz x{harmonic}: {error} degrees");
                }
            }
        }
    }

    /// At the second harmonic the residual modulation of the light, at the first one, is much larger
    /// than the signal of the gas.
    #[test]
    fn the_other_harmonic_and_the_offset_are_rejected() {
        let mut signal = line(2012.7, 0, 0.3, 1.0, 20.0);
        for (x, gas) in signal.iter_mut().zip(line(2012.7, 0, 0.001, 2.0, 0.0)) {
            *x += gas + 0.1;
        }
        let found = demodulate(&signal, &square(2012.7, 0), 2).unwrap();
        assert!((found.vector.norm() - 0.001).abs() < 2e-4, "{found:?}");
    }

    /// Any doubt on the reference gives no value, and never a plausible zero.
    #[test]
    fn a_bad_reference_is_refused() {
        let signal = line(2000.0, 0, 0.1, 1.0, 0.0);
        // Pseudo-random numbers: a microphone connected in place of the reference.
        let mut seed = 1_u32;
        let noise: Vec<f32> = (0..LENGTH)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 16) as f32 / 65_536.0 - 0.5
            })
            .collect();
        for reference in [
            vec![],
            vec![0.3; LENGTH],
            noise,
            square(2000.0, 0)[..1000].to_vec(),
        ] {
            assert_eq!(
                demodulate(&signal, &reference, 1),
                Err(MeasurementStatus::NoReference)
            );
        }
        // Twelve times 2 kHz is beyond what 48 kHz can record.
        assert_eq!(
            demodulate(&signal, &square(2000.0, 0), 12),
            Err(MeasurementStatus::NoReference)
        );
        let broken = vec![f32::NAN; LENGTH];
        assert_eq!(
            demodulate(&broken, &square(2000.0, 0), 1),
            Err(MeasurementStatus::InvalidSamples)
        );
    }

    /// With the phase set, a signal in opposition is negative and one in quadrature is zero. The
    /// modulus cannot make this difference.
    #[test]
    fn the_phase_gives_a_sign_to_the_measurement() {
        for (phase, expected) in [(30.0, 0.01), (120.0, 0.0), (210.0, -0.01)] {
            let signal = line(2012.7, 0, 0.01, 1.0, phase);
            let input = frame(vec![signal.clone(), signal, square(2012.7, 0)], 1);
            let mut node = LockInNode::new("n".into())
                .with_averaging(0.0)
                .with_phase(Some(30.0));
            node.process(input.clone()).unwrap();
            assert!((result(&node).amplitude - expected).abs() < 1e-3);
            node.configure(&json!({ "phase_degrees": null })).unwrap();
            node.process(input).unwrap();
            assert!((result(&node).amplitude - 0.01).abs() < 1e-4);
        }
    }

    /// The first frames are not published: their noise is higher than the user expects. A fault is
    /// told at once, then the frames before it still count.
    #[test]
    fn the_average_fills_and_survives_a_bad_frame() {
        let mut node = LockInNode::new("n".into()).with_averaging(6.0 * LENGTH as f64 / RATE);
        let signal = line(2000.0, 0, 0.01, 1.0, 0.0);
        let mut statuses = Vec::new();
        for number in 0..7 {
            let mut channels = vec![signal.clone(), signal.clone(), square(2000.0, 0)];
            if number == 4 {
                channels.pop(); // cable of the reference unplugged for one frame
            }
            node.process(frame(channels, number)).unwrap();
            statuses.push(result(&node).status.as_str());
        }
        assert_eq!(
            statuses,
            [
                "averaging",
                "averaging",
                "valid",
                "valid",
                "no_reference",
                "valid",
                "valid"
            ]
        );
        assert_eq!(result(&node).processing_metadata["averaged_frames"], "5");
    }

    /// Another modulation frequency is another measurement: the two must not be mixed.
    #[test]
    fn a_change_of_frequency_starts_a_new_average() {
        let mut node = LockInNode::new("n".into()).with_averaging(0.4);
        for (number, frequency) in [2000.0, 2000.0, 2000.0, 2100.0].into_iter().enumerate() {
            let signal = line(frequency, 0, 0.01, 1.0, 0.0);
            let input = vec![signal.clone(), signal, square(frequency, 0)];
            node.process(frame(input, number as u64)).unwrap();
        }
        assert_eq!(result(&node).status, MeasurementStatus::Averaging);
    }

    /// A wrong setting is refused as a whole, and a copy of the node keeps every setting.
    #[test]
    fn settings_are_checked_and_copied() {
        let mut node = LockInNode::new("n".into());
        for bad in [
            json!({ "harmonic": 0 }),
            json!({ "harmonic": 1.5 }),
            json!({ "reference_channel": "3" }),
            json!({ "averaging_seconds": 2.0, "phase_degrees": 1000 }),
        ] {
            assert!(node.configure(&bad).is_err(), "{bad}");
        }
        assert_eq!(node.settings(), LockInNode::new("n".into()).settings());

        let good = json!({ "harmonic": 2, "reference_channel": 2, "averaging_seconds": 10,
                           "phase_degrees": 133, "saturation_level": 0.7 });
        assert!(node.update_config(&good).unwrap());
        assert!(!node.update_config(&good).unwrap(), "nothing new");
        let copy = node.clone_node();
        let copy = copy.as_any().downcast_ref::<LockInNode>().unwrap();
        assert_eq!(copy.settings(), (2, 2, 10.0, Some(133.0), 0.7));
    }

    /// After a reset the old value must not stay visible.
    #[test]
    fn a_reset_removes_the_result() {
        let signal = line(2000.0, 0, 0.01, 1.0, 0.0);
        let mut node = LockInNode::new("n".into()).with_averaging(0.0);
        let input = frame(vec![signal.clone(), signal, square(2000.0, 0)], 1);
        node.process(input).unwrap();
        node.reset();
        assert!(node
            .shared_state
            .try_read()
            .unwrap()
            .peak_results
            .is_empty());
    }
}

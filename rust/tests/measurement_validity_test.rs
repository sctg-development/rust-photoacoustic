// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! What the analyzer publishes must describe the gas, or say that it does not know.
//!
//! The signal goes through a real processing graph (difference of the microphones, peak finder,
//! concentration, action node), because most of these faults come from the way the nodes work
//! together. Each test covers one way of publishing a credible but false concentration:
//!
//! - an amplitude that is not proportional to the sound, or that depends on the FFT size;
//! - a noise taken for a line;
//! - a value hidden or limited without saying so;
//! - the last good value kept, with a new date, after the loss of the signal.

use rust_photoacoustic::acquisition::AudioFrame;
use rust_photoacoustic::config::PhotoacousticConfig;
use rust_photoacoustic::processing::computing_nodes::{
    ActionNode, ComputingSharedData, ConcentrationNode, ConcentrationResult, MeasurementStatus,
    PeakFinderNode, PeakResult, SharedComputingState, UniversalActionNode,
};
use rust_photoacoustic::processing::nodes::{ProcessingData, ProcessingNode};
use rust_photoacoustic::processing::{ChannelMixerNode, InputNode, MixStrategy, ProcessingGraph};
use rust_photoacoustic::utility::noise_generator::NoiseGenerator;
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::RwLock;

/// A usual rate of the sound cards. Different from the 44.1 kHz default, so that a rate that is not
/// passed on would show as a wrong frequency.
const SAMPLE_RATE: u32 = 48_000;
/// Samples in each frame, 85 ms. It is also the default FFT size: one frame then fills the window.
const FRAME: usize = 4096;
/// Sensitivity of the test calibration, in ppm for a full-scale signal. The value is arbitrary.
const PPM_PER_UNIT: f64 = 1000.0;

/// Analyzer fed frame by frame, with a clock of its own.
///
/// No sound card and no waiting: the frames are computed, and their dates too. The tests are thus
/// fast and give the same result on every computer.
struct Analyzer {
    /// Complete graph: the faults to detect cross several nodes.
    graph: ProcessingGraph,
    /// What the API, the Modbus server and the alarms read.
    state: SharedComputingState,
    /// Fixed seed: a failure can be reproduced.
    noise: NoiseGenerator,
    /// Number of samples already played: the phase of the sine wave continues between frames.
    played: usize,
    /// Date of the last frame, in the past: a node that used the current time would be caught.
    clock: SystemTime,
}

impl Analyzer {
    /// Graph with the difference of the two microphones, an FFT of `fft_size` points and a linear
    /// calibration.
    fn new(fft_size: usize) -> Self {
        let state: SharedComputingState = Arc::new(RwLock::new(ComputingSharedData::default()));
        let mut graph = ProcessingGraph::new();
        graph.set_shared_computing_state(Some(state.clone()));
        let nodes: Vec<Box<dyn ProcessingNode>> = vec![
            Box::new(InputNode::new("input".into())),
            Box::new(ChannelMixerNode::new("mix".into(), MixStrategy::Subtract)),
            Box::new(
                PeakFinderNode::new_with_shared_state("peak".into(), Some(state.clone()))
                    .with_sample_rate(SAMPLE_RATE)
                    .with_fft_size(fft_size)
                    // Same range as the example configuration: the width sets the number of bins
                    // used to estimate the noise.
                    .with_frequency_range(1800.0, 2200.0),
            ),
            Box::new(
                ConcentrationNode::new_with_shared_state("ppm".into(), Some(state.clone()))
                    .with_peak_finder_source("peak".into())
                    .with_polynomial_coefficients([0.0, PPM_PER_UNIT, 0.0, 0.0, 0.0])
                    // Disabled: only the peak finder must decide that there is no line.
                    .with_min_amplitude_threshold(0.0),
            ),
            Box::new(
                UniversalActionNode::new_with_shared_state("action".into(), Some(state.clone()))
                    .with_history_buffer_capacity(100)
                    .with_monitored_node("ppm".into()),
            ),
        ];
        let ids = ["input", "mix", "peak", "ppm", "action"];
        for node in nodes {
            graph.add_node(node).unwrap();
        }
        // A simple chain: each node receives the output of the previous one.
        for pair in ids.windows(2) {
            graph.connect(pair[0], pair[1]).unwrap();
        }
        Self {
            graph,
            state,
            noise: NoiseGenerator::new(1),
            played: 0,
            clock: SystemTime::now() - Duration::from_secs(20),
        }
    }

    /// Plays frames made by `sample(time, noise)`, which returns the two microphones. `noise` is a
    /// new value in -1..1 for each sample.
    fn play(&mut self, frames: usize, sample: impl Fn(f32, f32) -> (f32, f32)) {
        for _ in 0..frames {
            let noise = self.noise.generate_mono(FRAME as u32, 1.0);
            let (a, b) = noise
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    // Reduced to one second to keep the accuracy of f32. Only whole frequencies in
                    // hertz are used, except in the test that says so.
                    let index = (self.played + i) % SAMPLE_RATE as usize;
                    sample(index as f32 / SAMPLE_RATE as f32, f32::from(*n) / 32768.0)
                })
                .unzip();
            self.played += FRAME;
            // Duration of a frame: the results of two frames must have two dates.
            self.clock += Duration::from_millis(85);
            let timestamp = self.clock.duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
            let frame = AudioFrame {
                channel_a: a,
                channel_b: b,
                extra_channels: vec![],
                sample_rate: SAMPLE_RATE,
                timestamp,
                frame_number: 0,
            };
            self.graph
                .execute(ProcessingData::AudioFrame(frame))
                .unwrap();
        }
    }

    /// Plays a photoacoustic signal: opposite phases in the two microphones. Their difference has
    /// the amplitude `amplitude`.
    fn play_gas(&mut self, frames: usize, frequency: f32, amplitude: f32) {
        self.play(frames, |t, _| {
            let x = amplitude / 2.0 * (TAU * frequency * t).sin();
            (x, -x)
        });
    }

    /// Latest result of the peak finder, usable or not.
    fn peak(&self) -> PeakResult {
        let state = self.state.try_read().unwrap();
        state.get_peak_result("peak").cloned().expect("a result")
    }

    /// Latest result of the concentration node, usable or not.
    fn concentration(&self) -> ConcentrationResult {
        let state = self.state.try_read().unwrap();
        state
            .get_concentration_result("ppm")
            .cloned()
            .expect("a result")
    }

    /// Checks that nothing usable is published anywhere, and why.
    fn assert_no_value(&self, status: MeasurementStatus) {
        let (peak, ppm) = (self.peak(), self.concentration());
        assert_eq!((peak.status, ppm.status), (status, status));
        // NaN and not zero: zero would read as "no gas".
        assert!(peak.amplitude.is_nan() && ppm.concentration_ppm.is_nan());
        assert_eq!(peak.concentration_ppm, None);
        let state = self.state.try_read().unwrap();
        assert_eq!(
            (
                state.peak_frequency,
                state.peak_amplitude,
                state.concentration_ppm
            ),
            (None, None, None)
        );
        // The clients that only look at the freshness must not be misled either.
        assert!(!state.has_recent_peak_data("peak"));
        assert!(!state.has_recent_concentration_data("ppm"));
    }
}

/// Compares two values with a relative tolerance.
///
/// Relative, because an error of calibration is a percentage of the value: the same limit is then
/// meaningful at 1 ppm and at 1000 ppm. A NaN always fails, since comparisons with NaN are false.
fn assert_close(value: f64, expected: f64, tolerance: f64) {
    assert!(
        (value / expected - 1.0).abs() <= tolerance,
        "{value} instead of {expected}"
    );
}

/// The law of the instrument: twice the sound, twice the gas. A calibration applied to decibels
/// gives a value that hardly moves when the gas is multiplied by a thousand.
#[test]
fn the_concentration_is_proportional_to_the_signal() {
    // Three decades, up to full scale after the difference of the microphones.
    for amplitude in [0.001, 0.01, 0.1, 1.0] {
        let mut a = Analyzer::new(FRAME);
        a.play_gas(5, 2000.0, amplitude);
        assert_close(
            a.concentration().concentration_ppm,
            f64::from(amplitude) * PPM_PER_UNIT,
            0.01,
        );
    }
}

/// `frame_size` is a compromise between speed and resolution: changing it must not require a new
/// calibration.
#[test]
fn the_concentration_does_not_depend_on_the_fft_size() {
    for fft_size in [1024, 2048, 4096, 8192] {
        let mut a = Analyzer::new(fft_size);
        // The largest window needs two frames to fill, then three detections to be validated.
        a.play_gas(8, 2000.0, 0.1);
        assert_close(a.concentration().concentration_ppm, 100.0, 0.01);
    }
}

/// The resonance moves with the temperature of the cell. Between two bins of the FFT the raw
/// amplitude drops by 15 %: it would look like a change of the gas.
#[test]
fn the_concentration_does_not_depend_on_the_position_between_bins() {
    let bin = SAMPLE_RATE as f32 / FRAME as f32;
    // 0.5 is the worst case: the energy is shared equally between two bins.
    for part in [0.0, 0.25, 0.5, 0.75] {
        let frequency = (170.0 + part) * bin;
        let mut a = Analyzer::new(FRAME);
        a.play_gas(5, frequency, 0.1);
        assert_close(a.concentration().concentration_ppm, 100.0, 0.02);
        // A bin is 12 Hz wide: this accuracy proves the interpolation.
        assert!((a.peak().frequency - frequency).abs() < 0.5);
    }
}

/// Without gas there is only noise: whatever its level, it must not become a concentration. The
/// highest bin of a noise is always "the maximum", so a comparison with the maximum accepts it.
#[test]
fn noise_alone_gives_no_concentration() {
    for level in [0.001, 0.05, 0.5] {
        let mut a = Analyzer::new(FRAME);
        // Thirty frames: a detection by chance needs only three in a row.
        a.play(30, |_, noise| (level * noise, -0.5 * level * noise));
        a.assert_no_value(MeasurementStatus::NoPeak);
    }
}

/// A line buried in the noise of the samples but clear in the spectrum is still measured: the
/// protection against noise must not make the analyzer blind.
#[test]
fn a_weak_line_in_noise_is_measured() {
    let mut a = Analyzer::new(FRAME);
    a.play(10, |t, noise| {
        // In one microphone the noise is twice as strong as the line.
        let x = 0.01 * (TAU * 2000.0 * t).sin();
        (x + 0.02 * noise, -x)
    });
    assert_eq!(a.concentration().status, MeasurementStatus::Valid);
    assert_close(a.concentration().concentration_ppm, 20.0, 0.1);
}

/// The most dangerous fault: the signal stops and the last concentration stays on the screen, dated
/// as if it had just been measured.
#[test]
fn a_dead_microphone_erases_the_value() {
    // Both microphones, then only one: the other one alone still gives half of the signal.
    for alive in [0.0, 1.0] {
        let mut a = Analyzer::new(FRAME);
        a.play_gas(5, 2000.0, 0.2);
        assert_eq!(a.concentration().status, MeasurementStatus::Valid);
        a.play(1, |t, _| (alive * 0.1 * (TAU * 2000.0 * t).sin(), 0.0));
        a.assert_no_value(MeasurementStatus::SilentInput);
    }
}

/// The gas disappears but the microphones still work: the value goes away after a few frames.
#[test]
fn the_end_of_the_line_erases_the_value() {
    let mut a = Analyzer::new(FRAME);
    a.play_gas(5, 2000.0, 0.2);
    let last = a.concentration().timestamp;
    a.play(1, |_, noise| (0.01 * noise, -0.01 * noise));
    // One bad frame is tolerated, but it must not rejuvenate the result.
    assert_eq!(a.concentration().status, MeasurementStatus::Valid);
    assert_eq!(a.concentration().timestamp, last);
    // The absence is confirmed after three frames, like a detection.
    a.play(4, |_, noise| (0.01 * noise, -0.01 * noise));
    a.assert_no_value(MeasurementStatus::NoPeak);
}

/// Near its limit the converter underestimates the signal: more gas would give less ppm. The
/// difference of the microphones does not show it, since a common noise cancels.
#[test]
fn a_saturated_input_gives_no_value() {
    // Two frames in the window, to check how long the fault lasts.
    let mut a = Analyzer::new(8192);
    a.play_gas(6, 2000.0, 0.2);
    a.play(1, |t, _| {
        // Same noise in both microphones: the difference is the usual clean signal.
        let common = 0.85 * (TAU * 100.0 * t).sin();
        let x = 0.1 * (TAU * 2000.0 * t).sin();
        (common + x, common - x)
    });
    a.assert_no_value(MeasurementStatus::Saturated);
    // The window holds two frames: the bad one is still in it during the next frame.
    a.play_gas(1, 2000.0, 0.2);
    a.assert_no_value(MeasurementStatus::Saturated);
    a.play_gas(4, 2000.0, 0.2);
    assert_close(a.concentration().concentration_ppm, 200.0, 0.01);
}

/// One NaN is enough to make the whole spectrum NaN: comparisons with NaN are false, and the old
/// value would stay.
#[test]
fn samples_that_are_not_numbers_give_no_value() {
    let mut a = Analyzer::new(FRAME);
    a.play_gas(5, 2000.0, 0.2);
    a.play(1, |t, noise| {
        let x = 0.1 * (TAU * 2000.0 * t).sin();
        (if noise > 0.9 { f32::NAN } else { x }, -x)
    });
    a.assert_no_value(MeasurementStatus::InvalidSamples);
    // The fault must not last: a NaN kept in a filter or in the smoothing would never go away.
    a.play_gas(5, 2000.0, 0.2);
    assert_close(a.concentration().concentration_ppm, 200.0, 0.01);
}

/// The date is the one of the sound: a client compares it with its own clock to know whether the
/// analyzer still works.
#[test]
fn results_carry_the_date_of_the_frame() {
    let mut a = Analyzer::new(FRAME);
    a.play_gas(5, 2000.0, 0.2);
    let expected = a.clock.duration_since(UNIX_EPOCH).unwrap().as_millis();
    for at in [a.peak().timestamp, a.concentration().timestamp] {
        assert_eq!(at.duration_since(UNIX_EPOCH).unwrap().as_millis(), expected);
    }
}

/// The history holds one entry for each measurement, with its status: a client draws a gap, and
/// neither a zero nor a plateau.
#[test]
fn the_history_shows_the_faults_and_no_duplicate() {
    let mut a = Analyzer::new(FRAME);
    a.play_gas(5, 2000.0, 0.2);
    a.play(2, |_, _| (0.0, 0.0));
    // Newest first: two faults, then the good measurements.
    let node = a.graph.get_universal_action_node("action").unwrap();
    let history = node.get_measurement_history(None);
    let mut dates: Vec<_> = history.iter().map(|m| m.timestamp).collect();
    dates.dedup();
    assert_eq!(dates.len(), history.len(), "one entry per measurement");
    assert_eq!(history[0].status, MeasurementStatus::SilentInput);
    // JSON has no NaN. The web client relies on `null`.
    let json = serde_json::to_value(&history).unwrap();
    assert!(json[0]["concentration_ppm"].is_null());
    assert_eq!(json[0]["status"], "silent_input");
    assert_eq!(json[2]["status"], "valid");
    assert_close(json[2]["concentration_ppm"].as_f64().unwrap(), 200.0, 0.01);
}

/// Runs a concentration node alone on a given peak.
///
/// A complete graph could not produce these cases with exact amplitudes. The node has its own
/// shared state here, so the peak is written directly in it.
fn convert(node: ConcentrationNode, amplitude: f32) -> ConcentrationResult {
    let mut node = node.with_peak_finder_source("peak".into());
    let state = node.get_shared_state().clone();
    state.try_write().unwrap().update_peak_result(
        "peak".into(),
        PeakResult {
            frequency: 2000.0,
            amplitude,
            concentration_ppm: None,
            status: MeasurementStatus::Valid,
            timestamp: SystemTime::now(),
            coherence_score: 1.0,
            processing_metadata: HashMap::new(),
        },
    );
    // The node ignores the samples: it only reads the peak.
    let no_sound = ProcessingData::SingleChannel {
        samples: vec![],
        sample_rate: SAMPLE_RATE,
        timestamp: 0,
        frame_number: 0,
    };
    node.process(no_sound).unwrap();
    let state = state.try_read().unwrap();
    state.get_concentration_result("ppm").cloned().unwrap()
}

/// Limits of the calibration. A `max(0)` or a `min(limit)` turns a NaN or an offset of the zero into
/// a credible value.
#[test]
fn the_limits_of_the_calibration_are_explicit() {
    let node = |a0: f64, a1: f64| {
        ConcentrationNode::new("ppm".into())
            .with_polynomial_coefficients([a0, a1, 0.0, 0.0, 0.0])
            .with_min_amplitude_threshold(0.01)
            .with_max_concentration(100.0)
    };
    let low = convert(node(0.0, 1000.0), 0.001);
    assert_eq!(low.status, MeasurementStatus::SignalTooLow);
    assert!(low.concentration_ppm.is_nan());

    // A leak must stay visible: the limit is published instead of nothing.
    let over = convert(node(0.0, 1000.0), 0.5);
    assert_eq!(over.status, MeasurementStatus::OverRange);
    assert_eq!(over.concentration_ppm, 100.0);

    // A mistake in the configuration file, for example.
    let wrong = convert(node(f64::NAN, 1000.0), 0.05);
    assert_eq!(wrong.status, MeasurementStatus::CalculationFailed);

    // Normal near zero: hiding the sign would bias every average upwards.
    let negative = convert(node(-60.0, 1000.0), 0.05);
    assert_eq!(negative.status, MeasurementStatus::Valid);
    assert_close(negative.concentration_ppm, -10.0, 1e-3);
}

/// The compensation is not written: a result must not claim it.
#[test]
fn the_temperature_compensation_is_not_claimed() {
    let node = ConcentrationNode::new("ppm".into()).with_temperature_compensation(true);
    assert!(!convert(node, 0.5).temperature_compensated);
}

/// After a change of the configuration the graph uses clones: writing to a state of their own, they
/// would leave the last value on every screen.
#[test]
fn clones_publish_in_the_same_state() {
    let state: SharedComputingState = Arc::new(RwLock::new(ComputingSharedData::default()));
    let peak = PeakFinderNode::new_with_shared_state("peak".into(), Some(state.clone()));
    let ppm = ConcentrationNode::new_with_shared_state("ppm".into(), Some(state.clone()));
    let peak = peak.clone_node();
    let ppm = ppm.clone_node();
    let peak = peak.as_any().downcast_ref::<PeakFinderNode>().unwrap();
    let ppm = ppm.as_any().downcast_ref::<ConcentrationNode>().unwrap();
    assert!(Arc::ptr_eq(&peak.get_shared_state(), &state));
    assert!(Arc::ptr_eq(ppm.get_shared_state(), &state));
}

/// Shared state with one concentration, for the alarms.
///
/// `age` is the time elapsed since the sound was recorded: 30 seconds is the limit used by the
/// alarms, the API and the Modbus server.
fn published(ppm: f64, status: MeasurementStatus, age: Duration) -> ComputingSharedData {
    let mut data = ComputingSharedData::default();
    data.update_concentration_result(
        "ppm".into(),
        ConcentrationResult {
            concentration_ppm: ppm,
            status,
            source_peak_finder_id: "peak".into(),
            spectral_line_id: None,
            polynomial_coefficients: [0.0; 5],
            source_amplitude: 0.1,
            source_frequency: 2000.0,
            temperature_compensated: false,
            timestamp: SystemTime::now() - age,
            processing_metadata: HashMap::new(),
        },
    );
    data
}

/// Number of alarms raised after reading `data` several times.
///
/// The threshold is high on purpose: only a real leak may exceed it. No driver is attached, the
/// counter of the node is enough and nothing is sent to the outside.
fn alarms(data: &ComputingSharedData) -> u64 {
    let mut node = UniversalActionNode::new("action".into())
        .with_history_buffer_capacity(10)
        .with_concentration_threshold(1000.0)
        .with_monitored_node("ppm".into());
    // Several reads of one result: the graph runs more often than the results change.
    for _ in 0..3 {
        node.update_from_computing_data(data).unwrap();
    }
    assert_eq!(node.get_history_buffer().len(), 1, "one measurement");
    node.get_status().unwrap()["performance"]["actions_triggered"]
        .as_u64()
        .unwrap()
}

/// An alarm for a leak, even above the range of the calibration, and for a measurement that stopped.
/// None for a normal value, for a short fault, or for the same result read again.
#[test]
fn alarms_follow_the_measurements() {
    use MeasurementStatus::{OverRange, Saturated, Valid};
    let (new, old) = (Duration::ZERO, Duration::from_secs(40));
    assert_eq!(alarms(&published(10.0, Valid, new)), 0);
    assert_eq!(alarms(&published(2000.0, Valid, new)), 1);
    // The limit of the node (100) is below the threshold (1000): the leak must be reported anyway.
    assert_eq!(alarms(&published(100.0, OverRange, new)), 1);
    // A single bad result is not an alarm: only thirty seconds without a value are.
    assert_eq!(alarms(&published(f64::NAN, Saturated, new)), 0);
    assert_eq!(alarms(&published(10.0, Valid, old)), 1);
}

/// `sampling_rate`, the name used by the example file, used to be ignored without any message: the
/// frequencies were then wrong by the ratio of the two rates.
#[test]
fn the_sampling_rate_of_the_configuration_is_read() {
    for name in ["sampling_rate", "sample_rate"] {
        let mut config = serde_json::to_value(PhotoacousticConfig::default()).unwrap();
        let fields = config.as_object_mut().unwrap();
        // Both names at once would be a duplicate field.
        fields.remove("sample_rate");
        fields.insert(name.into(), 48_000.into());
        let config: PhotoacousticConfig = serde_json::from_value(config).unwrap();
        assert_eq!(config.sample_rate, 48_000, "{name}");
    }
}

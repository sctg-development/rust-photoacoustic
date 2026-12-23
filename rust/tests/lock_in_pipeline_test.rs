// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Synchronous detection from the source to the concentration, through a graph described as in the
//! configuration file.
//!
//! These tests answer the questions of the user of the analyser: is the concentration right, is it
//! zero without gas, and does it go away when it cannot be trusted? The signal comes from
//! `SynchronousSimulator`, whose amplitude is exact and whose microphones have independent noise.

use rust_photoacoustic::acquisition::{AudioFrame, SynchronousSimulator};
use rust_photoacoustic::config::{PhotoacousticConfig, SimulatedSourceConfig};
use rust_photoacoustic::processing::computing_nodes::{
    ComputingSharedData, ConcentrationResult, MeasurementStatus, PeakResult,
};
use rust_photoacoustic::processing::{ProcessingData, ProcessingGraph};
use serde_json::json;
use std::sync::Arc;
use tokio::sync::RwLock;

/// About 10 s of sound at 48 kHz, the duration of the average.
const FRAMES: usize = 117;

/// The two microphones are in opposition: their difference doubles the signal. The scale is thus
/// 100 ppm for an amplitude of 1 % in each microphone.
const PPM_PER_AMPLITUDE: f64 = 5_000.0;

/// Simulated analyser, `amplitude` and `noise` being those of each microphone.
fn simulator(amplitude: f32, noise: f32, seed: u64) -> SynchronousSimulator {
    let config = PhotoacousticConfig {
        // Between two lines of the FFT and not a divider of the sample rate: the worst case, and the
        // usual one on a real instrument.
        frequency: 2012.7,
        sample_rate: 48_000,
        frame_size: 4096,
        ..PhotoacousticConfig::default()
    };
    let simulation = SimulatedSourceConfig {
        signal_amplitude: amplitude,
        background_noise_amplitude: noise,
        // The cell puts its microphones on two opposite sides of the resonance.
        phase_opposition_degrees: 180.0,
        ..SimulatedSourceConfig::default()
    };
    SynchronousSimulator::new(&config, &simulation, seed).unwrap()
}

/// Graph of a complete analyser: difference of the microphones, lock-in, concentration.
///
/// The peak finder runs beside the lock-in on the same signal, to compare them.
struct Analyser {
    /// Built from JSON, like the configuration file: the names of the parameters are tested too
    graph: ProcessingGraph,
    /// Where the nodes publish, and where the API and Modbus read
    state: Arc<RwLock<ComputingSharedData>>,
}

impl Analyser {
    /// Builds the graph with these `parameters` of the lock-in.
    fn new(lock_in: serde_json::Value) -> Self {
        // The nodes are in the order of a real analyser: raw microphones, difference, detection,
        // concentration. The reference does not follow this path: the lock-in reads it at the input of
        // the graph, because the mixer gives a single channel and would destroy it.
        let config = serde_json::from_value(json!({
            "id": "test",
            "nodes": [
                { "id": "input", "node_type": "input", "parameters": {} },
                { "id": "difference", "node_type": "channel_mixer",
                  "parameters": { "strategy": "subtract" } },
                { "id": "peak", "node_type": "computing_peak_finder",
                  "parameters": { "frequency_min": 1900.0, "frequency_max": 2100.0 } },
                { "id": "lock_in", "node_type": "computing_lock_in", "parameters": lock_in },
                { "id": "ppm", "node_type": "computing_concentration",
                  "parameters": {
                      "computing_peak_finder_id": "lock_in",
                      "polynomial_coefficients": [0.0, PPM_PER_AMPLITUDE, 0.0, 0.0, 0.0],
                      "min_amplitude_threshold": 0.0 } }
            ],
            "connections": [
                { "from": "input", "to": "difference" },
                { "from": "difference", "to": "peak" },
                { "from": "peak", "to": "lock_in" },
                { "from": "lock_in", "to": "ppm" }
            ],
            "output_node": "ppm"
        }))
        .unwrap();
        // Shared with the graph, so that the tests read the results without asking the nodes.
        let state = Arc::new(RwLock::new(ComputingSharedData::default()));
        let graph =
            ProcessingGraph::from_config_with_computing_state(&config, Some(Arc::clone(&state)))
                .unwrap();
        Self { graph, state }
    }

    /// Measures one frame and gives the results of the concentration and of a node.
    fn run(&mut self, frame: AudioFrame, node: &str) -> (ConcentrationResult, Option<PeakResult>) {
        self.graph
            .execute(ProcessingData::AudioFrame(frame))
            .unwrap();
        // Nobody else holds the lock here: a failure would be a node that forgot to release it.
        let state = self.state.try_read().unwrap();
        (
            // Always present, even after a fault: a missing entry would hide it from the user.
            state.concentration_results["ppm"].clone(),
            state.peak_results.get(node).cloned(),
        )
    }

    /// Measures for the duration of the average and gives the last concentration.
    fn measure(&mut self, source: &mut SynchronousSimulator) -> ConcentrationResult {
        for _ in 1..FRAMES {
            self.run(source.next_frame(), "lock_in");
        }
        self.run(source.next_frame(), "lock_in").0
    }
}

/// Settings of a normal measurement. The simulator has no delay, so the phase of the gas is zero.
fn settings() -> serde_json::Value {
    json!({ "averaging_seconds": 10.0, "phase_degrees": 0.0 })
}

/// Three decades of concentration in the same noise: the measurement stays proportional.
#[test]
fn the_concentration_follows_the_signal() {
    for (amplitude, expected) in [(0.0001, 1.0), (0.001, 10.0), (0.01, 100.0), (0.1, 1000.0)] {
        // The seed is fixed: a test that fails once in a thousand would teach people to ignore it.
        let mut source = simulator(amplitude, 0.01, 7);
        let result = Analyser::new(settings()).measure(&mut source);
        assert_eq!(result.status, MeasurementStatus::Valid);
        // The noise is 0.014 on the difference: 0.014 * sqrt(2 / 479232 samples) is 0.14 ppm.
        let error = (result.concentration_ppm - expected).abs();
        assert!(error < 0.6 + 0.005 * expected, "{expected} ppm: {result:?}");
        // Measured on the reference: nothing in the settings gives the frequency.
        assert_eq!(result.source_frequency.round(), 2013.0);
    }
}

/// The reason to be of this node: a line 100 times below the noise, that the peak finder misses.
#[test]
fn a_signal_far_below_the_noise_is_measured() {
    let mut source = simulator(0.0005, 0.05, 3);
    let mut analyser = Analyser::new(settings());
    let ppm = analyser.measure(&mut source).concentration_ppm;
    assert!((ppm - 5.0).abs() < 2.8, "{ppm} ppm, expected 5 +/- 4 sigma");
    // The same signal, seen by the other method: it honestly says that it sees nothing.
    let peak = analyser.run(source.next_frame(), "peak").1.unwrap();
    assert_eq!(peak.status, MeasurementStatus::NoPeak);
}

/// Without gas the analyser says zero, and says it as a valid measurement. The values fall on both
/// sides of zero and have the noise that the node announces.
#[test]
fn zero_gas_is_a_valid_zero() {
    let (mut sum, mut squares, mut announced) = (0.0, 0.0, 0.0);
    // A single zero could be luck: only several independent runs show the spread.
    let runs = 12;
    // Another seed is another day of measurement, with the same instrument.
    for seed in 0..runs {
        let mut analyser = Analyser::new(json!({ "averaging_seconds": 2.0, "phase_degrees": 0.0 }));
        let mut source = simulator(0.0, 0.01, seed);
        for _ in 0..23 {
            analyser.run(source.next_frame(), "lock_in");
        }
        let (result, peak) = analyser.run(source.next_frame(), "lock_in");
        assert_eq!(result.status, MeasurementStatus::Valid);
        // The value shown to the user next to the measurement.
        let noise = &peak.unwrap().processing_metadata["noise_amplitude"];
        announced += noise.parse::<f64>().unwrap() * PPM_PER_AMPLITUDE / runs as f64;
        sum += result.concentration_ppm;
        squares += result.concentration_ppm.powi(2);
    }
    let (mean, rms) = (sum / runs as f64, (squares / runs as f64).sqrt());
    // Theory: 0.01 * sqrt(2) * sqrt(2 / (24 * 4096)) * 5000 = 0.32 ppm.
    // The announced noise is an average of many frames, thus close to the theory; the mean and the
    // spread of 12 values are not, hence the wide limits.
    assert!((announced - 0.32).abs() < 0.05, "announced {announced} ppm");
    assert!(mean.abs() < 0.32, "mean {mean} ppm");
    assert!((0.15..0.55).contains(&rms), "rms {rms} ppm");
}

/// Each fault removes the concentration at once, with its reason.
#[test]
fn a_fault_removes_the_concentration() {
    let mut source = simulator(0.01, 0.001, 1);
    // No average: a fault must be seen in its own frame, and forgotten in the next one.
    let mut analyser = Analyser::new(json!({ "averaging_seconds": 0.0 }));
    let good = analyser.run(source.next_frame(), "lock_in").0;
    assert_eq!(good.status, MeasurementStatus::Valid);

    // In order: stereo card, unplugged cable, dead microphone, one saturated sample.
    type Damage = fn(&mut AudioFrame);
    let faults: [(Damage, MeasurementStatus); 4] = [
        (|f| f.extra_channels.clear(), MeasurementStatus::NoReference),
        (
            |f| f.extra_channels[0].fill(0.0),
            MeasurementStatus::NoReference,
        ),
        (|f| f.channel_b.fill(0.0), MeasurementStatus::SilentInput),
        (|f| f.channel_a[100] = 1.0, MeasurementStatus::Saturated),
    ];
    for (damage, expected) in faults {
        let mut frame = source.next_frame();
        damage(&mut frame);
        let result = analyser.run(frame, "lock_in").0;
        assert_eq!(result.status, expected);
        // NaN and not zero: zero would mean that there is no gas.
        assert!(result.concentration_ppm.is_nan());
        // The analyser recovers alone, without a restart.
        let next = analyser.run(source.next_frame(), "lock_in").0;
        assert_eq!(next.status, MeasurementStatus::Valid);
    }
}

/// A lost frame must not turn the phase: the reference is measured again in each frame.
#[test]
fn lost_frames_do_not_change_the_result() {
    let mut source = simulator(0.01, 0.0, 1);
    let mut analyser = Analyser::new(json!({ "averaging_seconds": 1.0, "phase_degrees": 0.0 }));
    // One frame out of two is lost, as on a computer that is too busy.
    let mut last = f64::NAN;
    for _ in 0..12 {
        // The phase of the laser goes on during the lost frame. An average that would count the frames
        // instead of measuring the reference would add vectors turned by an unknown angle, and the
        // result would fall towards zero without any error.
        source.next_frame(); // never given to the graph
        last = analyser
            .run(source.next_frame(), "lock_in")
            .0
            .concentration_ppm;
    }
    assert!((last - 100.0).abs() < 0.5, "{last} ppm");
}

/// Stereo card: the difference of the microphones on the left, the reference on the right.
#[test]
fn a_stereo_card_can_carry_the_reference() {
    // No mixer: the subtraction is made by an analog circuit before the card. This saves a channel,
    // but nobody can tell any more which microphone is dead.
    let config = serde_json::from_value(json!({
        "id": "stereo",
        "nodes": [
            { "id": "input", "node_type": "input", "parameters": {} },
            { "id": "lock_in", "node_type": "computing_lock_in",
              "parameters": { "reference_channel": 2, "averaging_seconds": 0.0 } }
        ],
        "connections": [{ "from": "input", "to": "lock_in" }],
        "output_node": "lock_in"
    }))
    .unwrap();
    let state = Arc::new(RwLock::new(ComputingSharedData::default()));
    let mut graph =
        ProcessingGraph::from_config_with_computing_state(&config, Some(Arc::clone(&state)))
            .unwrap();
    // The reference takes the place of the second microphone.
    let mut frame = simulator(0.02, 0.0, 1).next_frame();
    frame.channel_b = frame.extra_channels.remove(0);
    graph.execute(ProcessingData::AudioFrame(frame)).unwrap();
    let amplitude = state.try_read().unwrap().peak_results["lock_in"].amplitude;
    assert!((amplitude - 0.02).abs() < 1e-4, "{amplitude}");
}

/// A wrong setting stops the start: the lock-in would otherwise publish a plausible zero.
#[test]
fn a_wrong_setting_is_refused_when_the_graph_is_built() {
    // 9 is above the highest harmonic accepted. Everything else is correct.
    let config = serde_json::from_value(json!({
        "id": "bad",
        "nodes": [
            { "id": "input", "node_type": "input", "parameters": {} },
            { "id": "lock_in", "node_type": "computing_lock_in", "parameters": { "harmonic": 9 } }
        ],
        "connections": [{ "from": "input", "to": "lock_in" }],
        "output_node": "lock_in"
    }))
    .unwrap();
    // The message must name the parameter: it is all that the user will see.
    let error = ProcessingGraph::from_config_with_computing_state(&config, None)
        .err()
        .expect("harmonic 9 does not exist");
    assert!(format!("{error:#}").contains("harmonic"), "{error:#}");
}

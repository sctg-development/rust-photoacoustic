// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Statistical and structural properties of the synthetic signal generators.
//!
//! The simulated sources feed the demo mode and most integration tests, so their contract is
//! pinned here: reproducibility for a given seed, buffer sizes, bounded amplitude and the
//! inter-channel correlation that the differential detection relies on.

use rust_photoacoustic::utility::noise_generator::NoiseGenerator;

/// Sample rate of all the signals, in Hz. A second of signal is therefore `FS` samples.
const FS: u32 = 48_000;

/// Splits an interleaved stereo buffer into (left, right) as f64.
///
/// In f64, as the sums of the tests below add tens of thousands of values.
fn split(stereo: &[i16]) -> (Vec<f64>, Vec<f64>) {
    let left = stereo.iter().step_by(2).map(|&s| s as f64).collect();
    let right = stereo
        .iter()
        .skip(1)
        .step_by(2)
        .map(|&s| s as f64)
        .collect();
    (left, right)
}

/// Correlation of two signals: 1 for the same shape, 0 without any relation, -1 in opposition.
///
/// It does not depend on their amplitudes, unlike a simple comparison of the samples.
fn pearson(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len() as f64;
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    let (mut cov, mut va, mut vb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        cov += (x - ma) * (y - mb);
        va += (x - ma).powi(2);
        vb += (y - mb).powi(2);
    }
    cov / (va.sqrt() * vb.sqrt())
}

/// Level of a signal, in steps of the converter.
fn rms(x: &[i16]) -> f64 {
    (x.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

/// A failing test must be reproducible: the same seed always gives the same samples.
#[test]
fn a_given_seed_reproduces_the_same_signal_and_another_seed_does_not() {
    let a = NoiseGenerator::new(42).generate_mono(2000, 0.5);
    let b = NoiseGenerator::new(42).generate_mono(2000, 0.5);
    let c = NoiseGenerator::new(43).generate_mono(2000, 0.5);
    assert_eq!(a, b);
    assert_ne!(a, c);
    let _ = NoiseGenerator::new_from_system_time().generate_mono(10, 0.5);
}

/// The other signals multiply these values: outside the range, they would saturate.
#[test]
fn random_sources_are_in_range_and_gaussian_is_centred() {
    let mut g = NoiseGenerator::new(1);
    for _ in 0..1000 {
        let u = g.random_float();
        assert!((-1.0..=1.0).contains(&u), "uniform sample {u}");
    }
    let n = 20_000;
    let samples: Vec<f32> = (0..n).map(|_| g.random_gaussian()).collect();
    let mean = samples.iter().sum::<f32>() / n as f32;
    // With 20 000 values, the average of a centred source stays below 0.02 almost always.
    assert!(mean.abs() < 0.05, "gaussian mean {mean}");
}

/// The sources cut the buffer in channels: a wrong size would mix the two microphones.
#[test]
fn buffer_sizes_and_amplitude_scaling() {
    let mut g = NoiseGenerator::new(7);
    assert_eq!(g.generate_mono(1000, 0.5).len(), 1000);
    assert_eq!(
        g.generate_stereo(1000, 0.5).len(),
        2000,
        "stereo is interleaved"
    );
    // The same seed on both sides: only the amplitude differs.
    // The level and not the highest sample, which a single random value would decide.
    let quiet = rms(&NoiseGenerator::new(7).generate_mono(5000, 0.1));
    let loud = rms(&NoiseGenerator::new(7).generate_mono(5000, 0.8));
    assert!(
        loud > 4.0 * quiet,
        "amplitude scales the output ({quiet} vs {loud})"
    );
    assert!(g.generate_mono(0, 0.5).is_empty());
}

/// Both signs are tried, and zero, where the channels must not share anything.
#[test]
fn requested_correlation_is_obtained() {
    let n = 20_000;
    for (target, lo, hi) in [(0.9, 0.8, 1.0), (0.0, -0.1, 0.1), (-0.9, -1.0, -0.8)] {
        let (l, r) = split(&NoiseGenerator::new(5).generate_correlated_stereo(n, 0.5, target));
        let c = pearson(&l, &r);
        assert!((lo..=hi).contains(&c), "target {target}: measured {c}");
    }
}

/// The demo mode uses these signals: without pulses above the noise it would show nothing.
#[test]
fn mock_photoacoustic_signals_contain_pulses_above_the_noise() {
    let n = FS; // one second
                // The same noise as in the signals below, but without the pulses.
    let noise_only = rms(&NoiseGenerator::new(3).generate_mono(n, 0.05));
    let mono = NoiseGenerator::new(3)
        .generate_mock_photoacoustic_mono(n, FS, 0.05, 2000.0, 0.04, 0.8, 1.0);
    assert_eq!(mono.len(), n as usize);
    assert!(
        rms(&mono) > 2.0 * noise_only,
        "pulses must stand out from the noise floor"
    );

    let stereo = NoiseGenerator::new(3)
        .generate_mock_photoacoustic_stereo(n, FS, 0.05, 2000.0, 0.04, 0.8, 1.0);
    assert_eq!(stereo.len(), 2 * n as usize);

    let correlated = NoiseGenerator::new(3)
        .generate_mock_photoacoustic_correlated(n, FS, 0.05, 2000.0, 0.04, 0.8, 1.0, 0.8);
    let (l, r) = split(&correlated);
    assert!(pearson(&l, &r) > 0.3, "channels share the pulse train");
}

/// The parameter must reach the signal, whatever its other settings.
#[test]
fn modulated_signal_responds_to_the_phase_opposition_parameter() {
    let make = |phase: f32| {
        let s = NoiseGenerator::new(9).generate_modulated_photoacoustic_stereo(
            FS, FS, 0.01, 2000.0, 0.8, 0.6, phase, 0.0, 0.0, 50.0,
        );
        assert_eq!(s.len(), 2 * FS as usize);
        let (l, r) = split(&s);
        pearson(&l, &r)
    };
    // 0 and 180 degrees must give opposite relationships between the two microphones.
    assert!((make(0.0) - make(180.0)).abs() > 1.0);
}

/// At 180 degrees the photoacoustic signal must be in opposition between the microphones, so
/// that the differential (left - right) doubles it and cancels the common-mode noise.
/// Regression: the sign used to be inverted, which put the signals in phase at 180 degrees
/// (and at the documented default of 175) and cancelled them in the difference.
#[test]
fn documented_180_degrees_puts_the_microphones_in_anti_phase() {
    let s = NoiseGenerator::new(9).generate_modulated_photoacoustic_stereo(
        FS, FS, 0.01, 2000.0, 0.8, 0.6, 180.0, 0.0, 0.0, 50.0,
    );
    let (l, r) = split(&s);
    assert!(pearson(&l, &r) < -0.5, "correlation {}", pearson(&l, &r));
}

/// Both values accepted by the configuration file must give a signal.
#[test]
fn universal_generator_supports_both_modulation_modes() {
    for mode in ["amplitude", "pulsed"] {
        let s = NoiseGenerator::new(11).generate_universal_photoacoustic_stereo(
            FS / 2,
            FS,
            0.02,
            2000.0,
            0.8,
            0.6,
            175.0,
            0.02,
            0.3,
            20.0,
            mode,
            0.005,
            100.0,
        );
        assert_eq!(s.len(), FS as usize, "{mode}");
        assert!(rms(&s) > 0.0, "{mode} produces a signal");
    }
}

/// One second of the simulated cell with the default opposition of the configuration.
///
/// Without any drift, so that the line stays exactly at 2000 Hz: the tests below look for it there
/// and nowhere else.
fn one_second_of_cell(seed: u32) -> Vec<i16> {
    let (background, resonance, depth, amplitude, opposition) = (0.02, 2000.0, 0.8, 0.6, 175.0);
    #[rustfmt::skip]
    let samples = NoiseGenerator::new(seed).generate_universal_photoacoustic_stereo(
        FS, FS, background, resonance, depth, amplitude, opposition,
        0.0, 0.0, 20.0, "amplitude", 0.005, 100.0,
    );
    samples
}

/// Amplitude of the component at `freq` (single-bin DFT).
///
/// Unlike an FFT, it reads any frequency, including one between two lines of the spectrum.
///
/// ### Parameters
///
/// * `x` - The signal, a whole second of it so that the neighbouring frequencies do not disturb
/// * `freq` - Frequency in Hz
///
/// The result has the unit of the signal.
fn amplitude_at(x: &[f64], freq: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (i, v) in x.iter().enumerate() {
        let a = 2.0 * std::f64::consts::PI * freq * i as f64 / FS as f64;
        re += v * a.cos();
        im += v * a.sin();
    }
    2.0 * re.hypot(im) / x.len() as f64
}

#[test]
fn the_default_opposition_makes_the_differential_double_the_signal() {
    // The documented default is 175 degrees: the difference left - right must carry about
    // twice the amplitude of a single microphone at the resonance, not cancel it.
    let generators: [(&str, Vec<i16>); 2] = [
        (
            "modulated",
            NoiseGenerator::new(21).generate_modulated_photoacoustic_stereo(
                FS, FS, 0.02, 2000.0, 0.8, 0.6, 175.0, 0.0, 0.0, 20.0,
            ),
        ),
        ("universal", one_second_of_cell(21)),
    ];
    for (name, stereo) in generators {
        let (left, right) = split(&stereo);
        let difference: Vec<f64> = left.iter().zip(&right).map(|(l, r)| l - r).collect();
        let ratio = amplitude_at(&difference, 2000.0) / amplitude_at(&left, 2000.0);
        assert!(
            ratio > 1.5,
            "{name}: differential/single-mic amplitude ratio {ratio:.2}"
        );
    }
}

#[test]
fn subtracting_the_channels_keeps_the_signal_and_adding_them_cancels_it() {
    // Convention of the whole chain: the simulated signal is in opposition of phase, so the
    // differential detection (channel_mixer / subtract) must double it, whereas an `add`
    // mixer would cancel it. The example configuration must use `subtract`.
    use rust_photoacoustic::processing::nodes::{
        ChannelMixerNode, MixStrategy, ProcessingData, ProcessingNode,
    };
    let stereo = one_second_of_cell(33);
    let (l, r) = split(&stereo);
    let frame = ProcessingData::DualChannel {
        channel_a: l.iter().map(|&v| (v / 32768.0) as f32).collect(),
        channel_b: r.iter().map(|&v| (v / 32768.0) as f32).collect(),
        sample_rate: FS,
        timestamp: 0,
        frame_number: 0,
    };
    // Through the real node of the processing chain, not a copy of its calculation.
    let mut mix = |strategy: MixStrategy| -> f64 {
        let mut node = ChannelMixerNode::new("mix".into(), strategy);
        match node.process(frame.clone()).unwrap() {
            ProcessingData::SingleChannel { samples, .. } => {
                let x: Vec<f64> = samples.iter().map(|&v| v as f64).collect();
                amplitude_at(&x, 2000.0)
            }
            other => panic!("unexpected {other:?}"),
        }
    };
    // Equal amplitudes are not possible, as the opposition is 175 and not 180 degrees: a small rest
    // remains in the sum.
    let subtracted = mix(MixStrategy::Subtract);
    let added = mix(MixStrategy::Add);
    assert!(
        subtracted > 20.0 * added,
        "subtract {subtracted:.4} vs add {added:.4}"
    );
}

/// One second of the universal simulation, asked in frames of `frame` samples, without any drift.
///
/// ### Parameters
///
/// * `frame` - Samples asked at each call; a divisor of the sample rate, for a complete second
/// * `signal` - Amplitude of the photoacoustic signal, zero for a cell without gas
/// * `background` - Amplitude of the ambient noise
///
/// ### Returns
///
/// The left and right channels.
fn simulated(frame: u32, signal: f32, background: f32) -> (Vec<f64>, Vec<f64>) {
    let mut generator = NoiseGenerator::new(5);
    let mut stereo = Vec::new();
    // 2010 Hz: a frame does not contain a whole number of periods.
    for _ in 0..FS / frame {
        stereo.extend(generator.generate_universal_photoacoustic_stereo(
            frame,
            FS,
            background,
            2010.0,
            0.8,
            signal,
            180.0,
            0.0,
            0.3,
            20.0,
            "amplitude",
            0.0,
            0.0,
        ));
    }
    split(&stereo)
}

/// The sources ask for one frame at a time: cutting the signal must not change it.
///
/// Regression: each frame started again from the phase zero, which spread the line over the
/// spectrum and lowered the measured amplitude.
#[test]
fn the_signal_is_continuous_from_one_frame_to_the_next() {
    assert_eq!(simulated(1000, 0.6, 0.05), simulated(FS, 0.6, 0.05));

    // The same rule for the other family of signals, whose pulses must keep their period.
    let pulses = |frame: u32| -> Vec<i16> {
        let mut generator = NoiseGenerator::new(5);
        (0..4800 / frame)
            .flat_map(|_| {
                generator.generate_mock_photoacoustic_mono(frame, FS, 0.0, 100.0, 0.002, 0.5, 0.5)
            })
            .collect()
    };
    // 100 samples end inside a pulse, where a counter that starts again would show.
    // 100 samples end inside a pulse period, where a counter that starts again would show.
    assert_eq!(pulses(100), pulses(4800));
}

/// A cell without gas is noisy too. A noise that disappears with the signal would make the
/// detection limit look perfect.
#[test]
fn the_noise_does_not_depend_on_the_signal() {
    let level = |signal, background| {
        let (left, right) = simulated(4800, signal, background);
        let difference: Vec<f64> = left.iter().zip(&right).map(|(l, r)| l - r).collect();
        // Next to the line, where only the noise remains.
        // Several frequencies, as the noise of a single one varies a lot from one to the next.
        let around = [1700.0, 1750.0, 1800.0, 2200.0, 2250.0, 2300.0];
        around
            .map(|f| amplitude_at(&difference, f))
            .iter()
            .sum::<f64>()
    };
    // Compared with the first versions of the simulator, whose noise was exactly zero here.
    let without_gas = level(0.0, 0.05);
    assert!(without_gas > 0.0);
    let ratio = level(0.1, 0.05) / without_gas;
    assert!((0.5..2.0).contains(&ratio), "{ratio}");
    assert!(level(0.0, 0.1) > 1.5 * without_gas);
}

/// Regression: in stereo the pulses were twice too rare and twice too long.
#[test]
fn mono_and_stereo_signals_have_the_same_pulses() {
    let make = |stereo: bool| -> Vec<bool> {
        let mut g = NoiseGenerator::new(1);
        let samples = if stereo {
            let s = g.generate_mock_photoacoustic_stereo(FS, FS, 0.0, 100.0, 0.002, 0.8, 0.8);
            s.into_iter().step_by(2).collect()
        } else {
            g.generate_mock_photoacoustic_mono(FS, FS, 0.0, 100.0, 0.002, 0.8, 0.8)
        };
        samples.iter().map(|s| *s != 0).collect()
    };
    // Where the samples are different from zero is compared, not their values: the amplitude of the
    // pulses has its own random part.
    let mono = make(false);
    assert_eq!(mono, make(true));
    // 100 pulses of 96 samples, the first of which is zero as the sine starts there.
    assert_eq!(mono.iter().filter(|on| **on).count(), 100 * 95);
}

/// Values that used to give a constant signal, or to stop the program.
#[test]
fn extreme_settings_still_give_a_signal() {
    // The random sequence stays at zero forever when it starts from zero.
    let noise = NoiseGenerator::new(0).generate_mono(100, 0.1);
    assert!(noise.iter().any(|sample| *sample != noise[0]));
    let mut g = NoiseGenerator::new(1);
    // More pulses than samples: the period would be zero, and the program would divide by it.
    let samples = g.generate_mock_photoacoustic_mono(10, 100, 0.0, 200.0, 0.1, 0.5, 0.5);
    assert_eq!(samples.len(), 10);
}

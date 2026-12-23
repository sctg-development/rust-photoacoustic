// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Statistical and structural properties of the synthetic signal generators.
//!
//! The simulated sources feed the demo mode and most integration tests, so their contract is
//! pinned here: reproducibility for a given seed, buffer sizes, bounded amplitude and the
//! inter-channel correlation that the differential detection relies on.

use rust_photoacoustic::utility::noise_generator::NoiseGenerator;

const FS: u32 = 48_000;

/// Splits an interleaved stereo buffer into (left, right) as f64.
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

fn rms(x: &[i16]) -> f64 {
    (x.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

#[test]
fn a_given_seed_reproduces_the_same_signal_and_another_seed_does_not() {
    let a = NoiseGenerator::new(42).generate_mono(2000, 0.5);
    let b = NoiseGenerator::new(42).generate_mono(2000, 0.5);
    let c = NoiseGenerator::new(43).generate_mono(2000, 0.5);
    assert_eq!(a, b);
    assert_ne!(a, c);
    let _ = NoiseGenerator::new_from_system_time().generate_mono(10, 0.5);
}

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
    assert!(mean.abs() < 0.05, "gaussian mean {mean}");
}

#[test]
fn buffer_sizes_and_amplitude_scaling() {
    let mut g = NoiseGenerator::new(7);
    assert_eq!(g.generate_mono(1000, 0.5).len(), 1000);
    assert_eq!(
        g.generate_stereo(1000, 0.5).len(),
        2000,
        "stereo is interleaved"
    );
    let quiet = rms(&NoiseGenerator::new(7).generate_mono(5000, 0.1));
    let loud = rms(&NoiseGenerator::new(7).generate_mono(5000, 0.8));
    assert!(
        loud > 4.0 * quiet,
        "amplitude scales the output ({quiet} vs {loud})"
    );
    assert!(g.generate_mono(0, 0.5).is_empty());
}

#[test]
fn requested_correlation_is_obtained() {
    let n = 20_000;
    for (target, lo, hi) in [(0.9, 0.8, 1.0), (0.0, -0.1, 0.1), (-0.9, -1.0, -0.8)] {
        let (l, r) = split(&NoiseGenerator::new(5).generate_correlated_stereo(n, 0.5, target));
        let c = pearson(&l, &r);
        assert!((lo..=hi).contains(&c), "target {target}: measured {c}");
    }
}

#[test]
fn mock_photoacoustic_signals_contain_pulses_above_the_noise() {
    let n = FS; // one second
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

/// Amplitude of the component at `freq` (single-bin DFT).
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
        (
            "universal",
            NoiseGenerator::new(21).generate_universal_photoacoustic_stereo(
                FS,
                FS,
                0.02,
                2000.0,
                0.8,
                0.6,
                175.0,
                0.0,
                0.0,
                20.0,
                "amplitude",
                0.005,
                100.0,
            ),
        ),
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
    let stereo = NoiseGenerator::new(33).generate_universal_photoacoustic_stereo(
        FS,
        FS,
        0.02,
        2000.0,
        0.8,
        0.6,
        175.0,
        0.0,
        0.0,
        20.0,
        "amplitude",
        0.005,
        100.0,
    );
    let (l, r) = split(&stereo);
    let frame = ProcessingData::DualChannel {
        channel_a: l.iter().map(|&v| (v / 32768.0) as f32).collect(),
        channel_b: r.iter().map(|&v| (v / 32768.0) as f32).collect(),
        sample_rate: FS,
        timestamp: 0,
        frame_number: 0,
    };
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
    let subtracted = mix(MixStrategy::Subtract);
    let added = mix(MixStrategy::Add);
    assert!(
        subtracted > 20.0 * added,
        "subtract {subtracted:.4} vs add {added:.4}"
    );
}

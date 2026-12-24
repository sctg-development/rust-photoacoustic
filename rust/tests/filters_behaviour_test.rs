// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Frequency behaviour, builders and run-time reconfiguration of the filters that are
//! actually usable in a processing graph (standard IIR and SciPy-style Butterworth).
//!
//! The reconfiguration rules matter operationally: a hot-reload with an out-of-range value
//! must be rejected (standard filters) or ignored (Butterworth) *without* disturbing the
//! filter that is currently running.

use rust_photoacoustic::preprocessing::filter::{
    BandpassFilter, ButterBandpassFilter, ButterHighpassFilter, ButterLowpassFilter, Filter,
    HighpassFilter, LowpassFilter,
};
use serde_json::json;

const FS: f32 = 48_000.0;

fn sine(freq: f32, n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / FS).sin())
        .collect()
}

/// RMS of the second half of the signal, to ignore the start-up transient.
fn tail_rms(x: &[f32]) -> f32 {
    let t = &x[x.len() / 2..];
    (t.iter().map(|v| v * v).sum::<f32>() / t.len() as f32).sqrt()
}

fn gain(filter: &dyn Filter, freq: f32) -> f32 {
    let input = sine(freq, 8192);
    let out = filter.apply(&input);
    assert_eq!(out.len(), input.len());
    tail_rms(&out) / tail_rms(&input)
}

#[test]
fn butterworth_filters_pass_and_reject_the_right_bands() {
    let low = ButterLowpassFilter::new(1000.0, 48_000.0, 4);
    assert!(gain(&low, 200.0) > 0.9 && gain(&low, 10_000.0) < 0.05);
    let high = ButterHighpassFilter::new(5000.0, 48_000.0, 4);
    assert!(gain(&high, 15_000.0) > 0.9 && gain(&high, 200.0) < 0.05);
    let band = ButterBandpassFilter::new(1500.0, 2500.0, 48_000.0, 4);
    assert!(gain(&band, 2000.0) > 0.8);
    assert!(gain(&band, 100.0) < 0.05 && gain(&band, 15_000.0) < 0.05);
}

#[test]
fn butterworth_builders_apply_their_parameters() {
    let low = ButterLowpassFilter::new_builder(1000.0)
        .with_sample_rate(48_000.0)
        .with_order(2);
    assert!(gain(&low, 100.0) > 0.9);
    let high = ButterHighpassFilter::new_builder(5000.0)
        .with_sample_rate(48_000.0)
        .with_order(2);
    assert!(gain(&high, 15_000.0) > 0.9);
    let band = ButterBandpassFilter::new_builder(1500.0, 2500.0)
        .with_sample_rate(48_000.0)
        .with_order(2);
    assert!(gain(&band, 2000.0) > 0.7);
}

#[test]
fn butterworth_update_config_accepts_valid_and_ignores_invalid_values() {
    let mut low = ButterLowpassFilter::new(1000.0, 48_000.0, 4);
    assert!(low
        .update_config(&json!({"cutoff_freq": 500.0, "order": 2}))
        .unwrap());
    assert!(gain(&low, 5000.0) < 0.05, "new cutoff must be in effect");
    assert!(!low.update_config(&json!({"cutoff_freq": -1.0})).unwrap());
    assert!(
        !low.update_config(&json!({"cutoff_freq": 30_000.0}))
            .unwrap(),
        "above Nyquist"
    );
    assert!(!low.update_config(&json!({"order": 0})).unwrap());
    assert!(!low.update_config(&json!({"order": 21})).unwrap());
    assert!(!low.update_config(&json!({"sample_rate": 0.0})).unwrap());
    assert!(low
        .update_config(&json!({"sample_rate": 44_100.0}))
        .unwrap());
    assert!(!low.update_config(&json!({})).unwrap());

    let mut high = ButterHighpassFilter::new(1000.0, 48_000.0, 4);
    assert!(high
        .update_config(&json!({"cutoff_freq": 2000.0, "sample_rate": 48_000.0, "order": 2}))
        .unwrap());
    assert!(!high.update_config(&json!({"cutoff_freq": 0.0})).unwrap());

    let mut band = ButterBandpassFilter::new(1500.0, 2500.0, 48_000.0, 4);
    assert!(band
        .update_config(
            &json!({"low_freq": 1000.0, "high_freq": 3000.0, "order": 2, "sample_rate": 48_000.0})
        )
        .unwrap());
    assert!(!band.update_config(&json!({"low_freq": -5.0})).unwrap());
    assert!(
        !band.update_config(&json!({"high_freq": 1.0})).unwrap(),
        "below low_freq"
    );
    assert!(!band.update_config(&json!({"order": 99})).unwrap());
}

#[test]
fn standard_filters_have_the_expected_frequency_response() {
    let low = LowpassFilter::new(1000.0)
        .with_sample_rate(48_000)
        .with_order(2);
    assert!(gain(&low, 100.0) > 0.9 && gain(&low, 15_000.0) < 0.2);
    let high = HighpassFilter::new(5000.0)
        .with_sample_rate(48_000)
        .with_order(2);
    assert!(gain(&high, 15_000.0) > 0.8 && gain(&high, 100.0) < 0.2);
    let band = BandpassFilter::new(2000.0, 200.0)
        .with_sample_rate(48_000)
        .with_order(2);
    assert!(gain(&band, 2000.0) > gain(&band, 200.0));
    band.reset_state();
}

#[test]
fn standard_bandpass_update_config_validates_every_field() {
    let mut f = BandpassFilter::new(2000.0, 200.0);
    assert!(f
        .update_config(
            &json!({"center_freq": 3000.0, "bandwidth": 300.0, "sample_rate": 44_100, "order": 4})
        )
        .unwrap());
    assert!(!f.update_config(&json!({})).unwrap());
    for bad in [
        json!({"center_freq": -1.0}),
        json!({"center_freq": 30_000.0}),
        json!({"center_freq": "x"}),
        json!({"bandwidth": 0.0}),
        json!({"bandwidth": "x"}),
        json!({"sample_rate": 0}),
        json!({"sample_rate": "x"}),
        json!({"order": 3}),
        json!({"order": 0}),
        json!({"order": "x"}),
    ] {
        assert!(f.update_config(&bad).is_err(), "{bad} must be rejected");
    }
}

#[test]
fn standard_lowpass_and_highpass_update_config_validate_every_field() {
    let mut low = LowpassFilter::new(1000.0);
    assert!(low
        .update_config(&json!({"cutoff_freq": 2000.0, "sample_rate": 44_100, "order": 3}))
        .unwrap());
    assert!(!low.update_config(&json!({})).unwrap());
    let mut high = HighpassFilter::new(1000.0);
    assert!(high
        .update_config(&json!({"cutoff_freq": 2000.0, "sample_rate": 44_100, "order": 3}))
        .unwrap());
    assert!(!high.update_config(&json!({})).unwrap());
    for bad in [
        json!({"cutoff_freq": -1.0}),
        json!({"cutoff_freq": 30_000.0}),
        json!({"cutoff_freq": "x"}),
        json!({"sample_rate": 0}),
        json!({"sample_rate": "x"}),
        json!({"order": 0}),
        json!({"order": "x"}),
    ] {
        assert!(low.update_config(&bad).is_err(), "lowpass: {bad}");
        assert!(high.update_config(&bad).is_err(), "highpass: {bad}");
    }
}

/// The amplitude is the measurement: the gain at the center must be 1 whatever the order. It was
/// 2, 5.2 and 16 for the orders 4, 6 and 8, and multiplied every concentration.
#[test]
fn the_bandpass_gain_is_one_at_the_center_and_minus_3_db_at_the_edges() {
    for order in [2, 4, 6, 8] {
        for (center, width) in [(2000.0, 100.0), (2000.0, 400.0), (4280.0, 200.0)] {
            // `gain` keeps the second half of 8192 samples: long enough for these bands.
            let band = || BandpassFilter::new(center, width).with_order(order);
            let middle = gain(&band(), center);
            assert!(
                (middle - 1.0).abs() < 0.02,
                "order {order}, {center} Hz: {middle}"
            );
            for edge in [center - width / 2.0, center + width / 2.0] {
                let level = gain(&band(), edge);
                assert!(
                    (level - 0.707).abs() < 0.04,
                    "order {order}, {edge} Hz: {level}"
                );
            }
        }
    }
}

/// A steeper filter must reject more, otherwise the order has no meaning.
#[test]
fn a_higher_order_rejects_more() {
    let far = |order| {
        gain(
            &BandpassFilter::new(2000.0, 200.0).with_order(order),
            2600.0,
        )
    };
    assert!(far(4) < far(2) / 3.0 && far(6) < far(4) / 3.0);
}

/// Every filter must give the same measurement with short and long audio frames.
#[test]
fn no_filter_depends_on_the_frame_size() {
    let filters: Vec<Box<dyn Filter>> = vec![
        Box::new(BandpassFilter::new(2000.0, 50.0).with_order(4)),
        Box::new(LowpassFilter::new(500.0).with_order(2)),
        Box::new(HighpassFilter::new(3000.0).with_order(2)),
        Box::new(ButterBandpassFilter::new(1975.0, 2025.0, FS as f64, 2)),
        Box::new(ButterLowpassFilter::new(500.0, FS as f64, 4)),
        Box::new(ButterHighpassFilter::new(3000.0, FS as f64, 4)),
    ];
    let signal = sine(2000.0, 8192);
    for (index, filter) in filters.iter().enumerate() {
        let whole = filter.fresh_copy().apply(&signal);
        let cut: Vec<f32> = signal
            .chunks(256)
            .flat_map(|frame| filter.apply(frame))
            .collect();
        assert_eq!(cut, whole, "filter {index}");
    }
}

/// An impossible band must not let the raw signal through: it would be taken for a measurement.
#[test]
fn an_impossible_band_gives_silence() {
    let filter = ButterBandpassFilter::new(30_000.0, 31_000.0, FS as f64, 4);
    assert!(filter.apply(&sine(2000.0, 64)).iter().all(|y| *y == 0.0));
}

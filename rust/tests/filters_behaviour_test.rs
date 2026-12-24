// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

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

/// Sampling frequency of the test signals, in Hz. It is also the default one of the filters.
const FS: f32 = 48_000.0;

/// Sine wave of amplitude 1.
///
/// * `freq` - frequency in Hz
/// * `n` - number of samples
fn sine(freq: f32, n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / FS).sin())
        .collect()
}

/// RMS of the second half of the signal, to ignore the start-up transient.
///
/// The narrower the band, the longer a filter needs to settle: this delay is a property of the
/// filter and not a fault, so it must not enter the measurement of the gain.
fn tail_rms(x: &[f32]) -> f32 {
    let t = &x[x.len() / 2..];
    (t.iter().map(|v| v * v).sum::<f32>() / t.len() as f32).sqrt()
}

/// Gain of a filter at one frequency: 1.0 lets the signal through unchanged.
///
/// The filter keeps the memory of the previous signal. A second call on the same filter starts with
/// the end of the first one, which the measurement on the second half makes negligible here.
fn gain(filter: &dyn Filter, freq: f32) -> f32 {
    let input = sine(freq, 8192);
    let out = filter.apply(&input);
    assert_eq!(out.len(), input.len());
    tail_rms(&out) / tail_rms(&input)
}

/// Each shape must keep its band and stop the rest. A low-pass built as a high-pass would still
/// give a signal, and only a measurement at two frequencies can reveal it.
///
/// The frequencies are far from the cutoffs, where the result hardly depends on the exact design.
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

/// A filter made with the builder must work like one made with `new`. The gains are only checked
/// inside the band: this proves that the result is usable, not that the order is the one requested.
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

/// Rules of the hot reload for the Butterworth filters: an impossible value is ignored, and the
/// answer `false` tells the caller that nothing changed.
///
/// The frequencies must be above 0 and below half the sampling frequency, the order from 1 to 20.
/// Beyond, the design has no solution or becomes unstable.
#[test]
fn butterworth_update_config_accepts_valid_and_ignores_invalid_values() {
    // One value at a time is wrong in what follows, so that each check is tested alone. The empty
    // object covers an update that concerns another part of the node.
    let mut low = ButterLowpassFilter::new(1000.0, 48_000.0, 4);
    assert!(low
        .update_config(&json!({"cutoff_freq": 500.0, "order": 2}))
        .unwrap());
    // The answer is not enough: the coefficients are kept from one frame to the next, and must be
    // computed again.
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

/// Same check as for the Butterworth filters, with wider tolerances: these low-pass and high-pass
/// filters are made of first-order stages, whose slope is gentle.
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

/// Unlike the Butterworth filters, this one answers an impossible value with an error, and an
/// absent value with `false`. The caller can then tell the user what is wrong.
///
/// Each field is tried with a value out of range and with a text. Order 3 is refused because a
/// band-pass is made of sections of order 2.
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

/// Same rules for the two others, except the order: they are made of first-order stages, so an odd
/// order such as 3 is valid.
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
    // Narrow and wide bands, at two places of the spectrum: an error of design may appear for one
    // of these cases only.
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
    // 600 Hz above the center, thus 500 Hz outside a band whose half-width is 100 Hz.
    let far = |order| {
        gain(
            &BandpassFilter::new(2000.0, 200.0).with_order(order),
            2600.0,
        )
    };
    assert!(far(4) < far(2) / 3.0 && far(6) < far(4) / 3.0);
}

/// Every filter must give the same measurement with short and long audio frames.
///
/// The length of the frames is a setting of the acquisition. It must not change the result: a click
/// at each junction would add frequencies that do not exist in the signal.
#[test]
fn no_filter_depends_on_the_frame_size() {
    // Narrow bands and low cutoffs: these filters remember the past for the longest time, and would
    // show the largest error if they started again at each frame.
    let filters: Vec<Box<dyn Filter>> = vec![
        Box::new(BandpassFilter::new(2000.0, 50.0).with_order(4)),
        Box::new(LowpassFilter::new(500.0).with_order(2)),
        Box::new(HighpassFilter::new(3000.0).with_order(2)),
        Box::new(ButterBandpassFilter::new(1975.0, 2025.0, FS as f64, 2)),
        Box::new(ButterLowpassFilter::new(500.0, FS as f64, 4)),
        Box::new(ButterHighpassFilter::new(3000.0, FS as f64, 4)),
    ];
    let signal = sine(2000.0, 8192);
    // Strict equality is possible: the same operations are made on the same numbers, only the cuts
    // differ.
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

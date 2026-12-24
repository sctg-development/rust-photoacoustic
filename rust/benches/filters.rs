// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Time needed to filter one audio frame
//!
//! The industrial target is a Raspberry Pi 5, which also acquires, computes and serves the web
//! interface. A frame of 4096 samples lasts 85 ms at 48 kHz: the printed time, multiplied by two
//! channels, must stay a very small part of it.
//!
//! Run it on the target itself: `cargo bench --bench filters`.

use criterion::{criterion_group, criterion_main, Criterion};
use rust_photoacoustic::preprocessing::filter::{
    BandpassFilter, ButterBandpassFilter, ButterLowpassFilter, Filter,
};
use std::hint::black_box;

/// Measure the filters that a configuration can realistically chain in front of the detection.
fn filter_one_frame(c: &mut Criterion) {
    let frame: Vec<f32> = (0..4096).map(|i| (i as f32 * 0.26).sin()).collect();
    let filters: [(&str, Box<dyn Filter>); 4] = [
        (
            "bandpass order 4",
            Box::new(BandpassFilter::new(2000.0, 200.0).with_order(4)),
        ),
        (
            "butter_bandpass order 2",
            Box::new(ButterBandpassFilter::new(1900.0, 2100.0, 48_000.0, 2)),
        ),
        (
            "butter_bandpass order 8",
            Box::new(ButterBandpassFilter::new(1900.0, 2100.0, 48_000.0, 8)),
        ),
        (
            "butter_lowpass order 4",
            Box::new(ButterLowpassFilter::new(5000.0, 48_000.0, 4)),
        ),
    ];
    for (name, filter) in &filters {
        c.bench_function(name, |b| b.iter(|| filter.apply(black_box(&frame))));
    }
}

criterion_group!(benches, filter_one_frame);
criterion_main!(benches);

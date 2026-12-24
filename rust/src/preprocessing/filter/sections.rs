// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Second-order sections with a memory that survives from one audio frame to the next
//!
//! The acquisition cuts one continuous signal into frames. A filter that starts from zero at each
//! frame spends its beginning settling, so its gain depends on `frame_size` and on its own
//! width: the narrower the band, the lower the measured amplitude. The sections here keep their
//! memory, and the result does not depend on where the signal was cut.

use std::sync::Mutex;

use log::warn;

/// Far below the resolution of any converter: 24 bits stop near 1e-7.
const NEGLIGIBLE: f64 = 1e-30;

/// Coefficients of one section, normalized so that `a0` is 1.
///
/// A first-order filter is a section whose `b[2]` and `a[1]` are zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Section {
    /// Coefficients of the input: current sample, previous one, the one before.
    pub b: [f64; 3],
    /// Coefficients of the output: previous sample, the one before.
    pub a: [f64; 2],
}

/// Everything that depends on the past samples.
#[derive(Debug, Default)]
struct Memory {
    /// The two delay elements of each section.
    delays: Vec<[f64; 2]>,
    /// Whether the last frame contained unusable samples, to report the fault only once.
    faulty: bool,
}

/// Sections applied one after the other.
#[derive(Debug)]
pub(super) struct SectionCascade {
    sections: Vec<Section>,
    /// `Filter::apply` takes `&self`: the memory needs its own lock.
    memory: Mutex<Memory>,
}

impl SectionCascade {
    /// Create a cascade that has seen no signal yet.
    pub fn new(sections: Vec<Section>) -> Self {
        let memory = Mutex::new(Memory {
            delays: vec![[0.0; 2]; sections.len()],
            faulty: false,
        });
        Self { sections, memory }
    }

    /// Forget the past signal.
    pub fn reset(&self) {
        let mut memory = self.lock();
        memory.delays.fill([0.0; 2]);
        memory.faulty = false;
    }

    /// Filter the next samples of the signal.
    ///
    /// A sample that is not a finite number counts as silence. It would otherwise stay in the
    /// memory for ever: one bad sample, then every measurement invalid until the restart.
    pub fn apply(&self, signal: &[f32]) -> Vec<f32> {
        let mut memory = self.lock();
        let mut rejected = 0_usize;

        let output = signal
            .iter()
            .map(|&sample| {
                let mut value = if sample.is_finite() {
                    f64::from(sample)
                } else {
                    rejected += 1;
                    0.0
                };
                // Transposed direct form II: the least sensitive to rounding for a narrow band.
                for (section, delay) in self.sections.iter().zip(memory.delays.iter_mut()) {
                    let result = section.b[0] * value + delay[0];
                    delay[0] = section.b[1] * value - section.a[0] * result + delay[1];
                    delay[1] = section.b[2] * value - section.a[1] * result;
                    value = result;
                }
                value as f32
            })
            .collect();

        if rejected > 0 && !memory.faulty {
            warn!("Filter: {rejected} samples are not finite numbers, replaced by silence");
        }
        memory.faulty = rejected > 0;
        // After the end of a signal the memory decreases without ever reaching zero. Numbers that
        // small are computed much more slowly by many processors, for an inaudible result.
        for delay in memory.delays.iter_mut().flatten() {
            if delay.abs() < NEGLIGIBLE {
                *delay = 0.0;
            }
        }
        output
    }

    /// Lock the memory, even after a panic in another thread: it only holds numbers, and stopping
    /// the measurement for them would be worse.
    fn lock(&self) -> std::sync::MutexGuard<'_, Memory> {
        self.memory
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A resonant section, whose memory lasts much longer than the frames of the tests.
    fn resonator() -> SectionCascade {
        SectionCascade::new(vec![Section {
            b: [0.01, 0.0, -0.01],
            a: [-1.93, 0.98],
        }])
    }

    /// The cutting into frames is a detail of the sound card: it must not change the measurement.
    #[test]
    fn the_result_does_not_depend_on_the_frame_size() {
        let signal: Vec<f32> = (0..1000).map(|i| (i as f32 * 0.2).sin()).collect();
        let whole = resonator().apply(&signal);
        for size in [1, 7, 256] {
            let filter = resonator();
            let cut: Vec<f32> = signal
                .chunks(size)
                .flat_map(|frame| filter.apply(frame))
                .collect();
            assert_eq!(cut, whole, "frames of {size} samples");
        }
    }

    /// One faulty sample disturbs the output for a moment, not for ever.
    #[test]
    fn a_faulty_sample_does_not_block_the_filter() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let filter = resonator();
            assert!(filter.apply(&[1.0, bad, 1.0]).iter().all(|y| y.is_finite()));
            let signal: Vec<f32> = (0..4000).map(|i| (i as f32 * 0.2).sin()).collect();
            let recovered = filter.apply(&signal);
            let reference = resonator().apply(&signal);
            assert!((recovered[3999] - reference[3999]).abs() < 1e-6);
        }
    }

    #[test]
    fn reset_forgets_the_past() {
        let filter = resonator();
        let first = filter.apply(&[1.0, 0.0, 0.0]);
        assert_ne!(filter.apply(&[1.0, 0.0, 0.0]), first);
        filter.reset();
        assert_eq!(filter.apply(&[1.0, 0.0, 0.0]), first);
    }
}

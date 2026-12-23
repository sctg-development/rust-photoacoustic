// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Sine wave of the laser modulation, and the square wave that follows it.
//!
//! The analyser finds the gas by synchronous detection: it needs a pure sine wave and a
//! reference whose phase never moves with respect to it. Both come from the same counter here,
//! sample by sample, and leave through the same hardware clock.
//!
//! Method: a phase that advances by a constant step at each sample, a table for the sine, and an
//! amplitude that moves slowly. Integers only: the processor has no floating point unit, and it has
//! 2560 clock cycles for each sample, shared with everything else.
//!
//! The mean current is not made here: it comes from its own DAC. This part only adds an alternating
//! current, which the board filters separately.
//!
//! The second harmonic, used by the detection, is made by the gas and not by this generator: the
//! sine must be pure for this reason.

/// Samples per second: 120 MHz / 20 / 128. An exact division of the processor clock gives a bit
/// clock without jitter; the usual 48 kHz would need a fractional one, heard as noise.
pub const SAMPLE_RATE: u32 = 46_875;
/// Delay of the filter inside the audio DAC, in samples. The square wave is late by the same
/// time, so that its edges fall on the zero crossings of the real current.
const DAC_DELAY: u32 = 22;
/// Samples in a quarter of a turn of the table.
const QUARTER: usize = 256;
/// The amplitude goes from zero to full scale in 0.1 s: a jump would sound like a gas pulse.
const RAMP: i32 = i32::MAX / (SAMPLE_RATE as i32 / 10);
/// Accepted frequencies in thousandths of a hertz.
const MILLIHERTZ: core::ops::RangeInclusive<u32> = 100..=20_000_000;

/// Generator of the modulation.
pub struct Synth {
    /// First quarter of the sine, plus the end point and one more for the interpolation.
    table: [i32; QUARTER + 2],
    /// Phase, a full turn is 2^32: it wraps by itself without any error.
    phase: u32,
    /// Advance of the phase for one sample: this is the frequency.
    step: u32,
    /// Advance of the square wave, in the same unit as the phase.
    sync_shift: u32,
    /// Present amplitude and the one asked, both Q31. They differ during a ramp.
    amplitude: i32,
    target: i32,
}

impl Default for Synth {
    fn default() -> Self {
        Self::new()
    }
}

impl Synth {
    /// Silent generator at 1 kHz.
    pub fn new() -> Self {
        let mut table = [0; QUARTER + 2];
        for (i, value) in table.iter_mut().enumerate() {
            // Double precision: single precision would limit the purity to about 140 dB less
            // rounding, and this only runs once.
            let angle = i as f64 / QUARTER as f64 * core::f64::consts::FRAC_PI_2;
            *value = (libm::sin(angle) * f64::from(i32::MAX)) as i32;
        }
        let mut synth = Self {
            table,
            phase: 0,
            step: 0,
            sync_shift: 0,
            amplitude: 0,
            target: 0,
        };
        synth.set_frequency(1_000_000, 0);
        synth
    }

    /// True when the generator accepts this frequency.
    pub fn accepts(millihertz: u32) -> bool {
        MILLIHERTZ.contains(&millihertz)
    }

    /// Changes the frequency without a jump of the phase. An unacceptable one is ignored.
    ///
    /// `sync_shift` moves the square wave, in thousandths of a turn.
    pub fn set_frequency(&mut self, millihertz: u32, sync_shift: u16) {
        if Self::accepts(millihertz) {
            // 64-bit product: the frequency keeps a resolution of 0.01 mHz over the whole range.
            self.step = ((u64::from(millihertz) << 32) / (u64::from(SAMPLE_RATE) * 1_000)) as u32;
            self.sync_shift = ((u64::from(sync_shift % 1_000) << 32) / 1_000) as u32;
        }
    }

    /// Changes the amplitude (Q31 of the full scale), reached by a ramp.
    pub fn set_amplitude(&mut self, q31: i32) {
        self.target = q31.max(0);
    }

    /// True when the output is zero and stays there: the DAC can be muted.
    pub fn silent(&self) -> bool {
        self.amplitude == 0 && self.target == 0
    }

    /// Sine of a phase, Q31.
    fn sine(&self, phase: u32) -> i32 {
        // The two highest bits give the quarter, the others the position inside it.
        let quarter = phase >> 30;
        let mut inside = phase & 0x3fff_ffff;
        if quarter & 1 == 1 {
            // Second and fourth quarters are the mirror of the first.
            inside = 0x4000_0000 - inside;
        }
        // 256 intervals, then a straight line between two points: the error stays below 5
        // millionths, under the noise of the DAC, with a table that fits in 1 KiB.
        let index = (inside >> 22) as usize;
        let fraction = i64::from(inside & 0x3f_ffff);
        let (a, b) = (
            i64::from(self.table[index]),
            i64::from(self.table[index + 1]),
        );
        let value = (a + (((b - a) * fraction) >> 22)) as i32;
        if quarter >= 2 { -value } else { value }
    }

    /// Fills one block.
    ///
    /// `frames` receives left and right samples in turn; only the left output is wired. `sync`
    /// receives one bit per frame, first frame in the highest bit: 32 frames per word.
    pub fn fill(&mut self, frames: &mut [[u32; 2]], sync: &mut [u32]) {
        debug_assert_eq!(frames.len(), sync.len() * 32);
        for (block, bits) in frames.as_chunks_mut::<32>().0.iter_mut().zip(sync) {
            *bits = 0;
            for frame in block {
                self.amplitude += (self.target - self.amplitude).clamp(-RAMP, RAMP);
                // The product of two Q31 numbers is Q62: 31 bits come back.
                let sample = (i64::from(self.sine(self.phase)) * i64::from(self.amplitude)) >> 31;
                // The DAC receives the number in two's complement: only its type changes here.
                *frame = [sample as i32 as u32, 0];
                let late = self
                    .phase
                    .wrapping_sub(self.step.wrapping_mul(DAC_DELAY))
                    .wrapping_add(self.sync_shift);
                // High during the positive half.
                *bits = (*bits << 1) | u32::from(late < 0x8000_0000);
                self.phase = self.phase.wrapping_add(self.step);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Samples as fractions of the full scale, and the bits of the square wave.
    ///
    /// Runs the generator and gives back what the pins would show.
    fn run(synth: &mut Synth, frames: usize) -> (Vec<f64>, Vec<bool>) {
        let mut samples = vec![[0; 2]; frames];
        let mut sync = vec![0; frames / 32];
        synth.fill(&mut samples, &mut sync);
        let bits = (0..frames)
            .map(|i| sync[i / 32] >> (31 - i % 32) & 1 == 1)
            .collect();
        (
            samples
                .iter()
                .map(|f| f64::from(f[0] as i32) / f64::from(i32::MAX))
                .collect(),
            bits,
        )
    }

    /// Harmonics would be measured as gas: they fall on the second harmonic used by the detection.
    #[test]
    fn the_sine_is_pure() {
        // The error of the table must stay far below the noise of the DAC (-100 dB).
        let synth = Synth::new();
        let worst = (0..100_000_u32)
            .map(|i| {
                // This step visits the whole turn, with positions that are never exact points of
                // the table.
                let phase = i.wrapping_mul(42_949);
                let exact = (f64::from(phase) / 2f64.powi(32) * core::f64::consts::TAU).sin();
                (f64::from(synth.sine(phase)) / f64::from(i32::MAX) - exact).abs()
            })
            .fold(0.0, f64::max);
        assert!(worst < 6e-6, "{worst}");
    }

    /// A cell full of gas answers to a sudden start by a ringing of many seconds.
    #[test]
    fn starts_softly_and_reaches_the_amplitude() {
        let mut synth = Synth::new();
        synth.set_amplitude(i32::MAX / 2);
        let (samples, _) = run(&mut synth, 9_600);
        let peak = |s: &[f64]| s.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
        assert!(peak(&samples[..96]) < 0.03);
        assert!((peak(&samples[4_800..]) - 0.5).abs() < 0.001);
        synth.set_amplitude(0);
        assert!(!synth.silent());
        run(&mut synth, 4_800);
        assert_eq!(peak(&run(&mut synth, 960).0), 0.0);
        assert!(synth.silent());
    }

    /// The analyser takes its phase from this signal. The test compares it with the samples as they
    /// leave the DAC, 22 samples late.
    #[test]
    fn the_square_wave_follows_the_delayed_sine() {
        let mut synth = Synth::new();
        synth.set_amplitude(i32::MAX);
        run(&mut synth, 9_600);
        let (samples, bits) = run(&mut synth, 960);
        for i in DAC_DELAY as usize..960 {
            let heard = samples[i - DAC_DELAY as usize];
            // Close to a zero crossing the sign is only rounding.
            if heard.abs() > 0.01 {
                assert_eq!(bits[i], heard > 0.0, "sample {i}");
            }
        }
    }

    /// Counts the periods in one second. The last part checks that an unacceptable frequency
    /// changes nothing: zero would leave a constant current instead of a modulation.
    #[test]
    fn frequency_is_exact_and_limited() {
        let mut synth = Synth::new();
        synth.set_frequency(2_000_000, 0);
        let (_, bits) = run(&mut synth, 46_880);
        let rises = bits.windows(2).filter(|w| !w[0] && w[1]).count();
        assert!((1_999..=2_001).contains(&rises), "{rises}");
        let step = synth.step;
        synth.set_frequency(0, 0);
        synth.set_frequency(30_000_000, 0);
        assert_eq!(synth.step, step);
    }
}

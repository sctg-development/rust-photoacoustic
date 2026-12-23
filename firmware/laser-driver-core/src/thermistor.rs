// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Thermistor (NTC) under a fixed 10k resistor: ratio of the divider <-> temperature.
//!
//! The same divider is used three times: laser (R38), gas cell (R438) and hot side of the
//! Peltier (R439). The converter and the divider share their reference, so only the ratio
//! `r = R / (R + 10k)` matters and the value of the supply cancels.
//!
//! A cold sensor has a high resistance, so the ratio falls when the temperature rises. This inverse
//! direction is the usual source of errors: every comparison of ratios in this crate goes through
//! the functions below or says it in a comment.

use serde::{Deserialize, Serialize};

/// Resistor above every thermistor, in ohms.
const PULL_UP_OHMS: f32 = 10_000.0;
/// 0 degree Celsius in kelvins.
const ZERO_C: f32 = 273.15;

/// Steinhart-Hart coefficients: 1/T = a + b ln(R) + c ln(R)^3, T in kelvins, R in ohms.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thermistor {
    /// Constant term.
    pub a: f32,
    /// Factor of ln(R).
    pub b: f32,
    /// Factor of ln(R)^3; zero gives the simple "beta" law.
    pub c: f32,
}

impl Thermistor {
    /// Thermistor described by its resistance at 25 degrees and its beta, the two figures that
    /// every data sheet gives. The three coefficients are more precise when they are known.
    pub fn from_beta(ohms_at_25: f32, beta: f32) -> Self {
        let b = 1.0 / beta;
        Self {
            a: 1.0 / (ZERO_C + 25.0) - b * libm::logf(ohms_at_25),
            b,
            c: 0.0,
        }
    }

    /// Checks that the law is usable: finite, and a resistance that falls when it gets warmer.
    ///
    /// A regulation that uses a law with the wrong sign heats when it should cool.
    pub fn is_sane(&self) -> bool {
        // Three points around the useful range are enough to see a wrong sign or exchanged
        // coefficients. The room value must also be near 25 degrees: the board is made for 10k
        // thermistors, and another one would give a wrong temperature everywhere.
        let at = |ohms| self.celsius(ohms / (ohms + PULL_UP_OHMS));
        match (at(30_000.0), at(10_000.0), at(3_000.0)) {
            (Some(cold), Some(room), Some(warm)) => {
                cold < room - 5.0 && room < warm - 5.0 && (15.0..35.0).contains(&room)
            }
            _ => false,
        }
    }

    /// Checks that the law can be used to regulate between two temperatures, whatever the
    /// resistance at 25 degrees is.
    ///
    /// Both ends must be measurable with the fixed 10k resistor: a 100k thermistor, for
    /// instance, would look like a cut wire when it is cold.
    pub fn covers(&self, cold: f32, warm: f32) -> bool {
        let sees = |t: f32| {
            self.celsius(self.ratio(t))
                .is_some_and(|back| (back - t).abs() < 0.5)
        };
        // The middle detects a law that is only right at its two ends.
        sees(cold) && sees(warm) && sees((cold + warm) / 2.0) && self.ratio(cold) > self.ratio(warm)
    }

    /// Temperature in degrees Celsius for a divider ratio, `None` for a cut or shorted sensor.
    pub fn celsius(&self, ratio: f32) -> Option<f32> {
        // Outside these limits (300 ohms to 190k) the wire is cut or shorted. A cut wire looks
        // like an extremely cold sensor: used as a measurement, it would mean heating for ever.
        if !(0.03..=0.95).contains(&ratio) {
            return None;
        }
        // Resistance of the thermistor from the ratio, then the law itself.
        let ln = libm::logf(PULL_UP_OHMS * ratio / (1.0 - ratio));
        let inverse = self.a + self.b * ln + self.c * ln * ln * ln;
        let celsius = 1.0 / inverse - ZERO_C;
        (inverse > 0.0 && celsius.is_finite()).then_some(celsius)
    }

    /// Divider ratio for a temperature in degrees Celsius.
    ///
    /// Bisection instead of the closed formula: it needs no cube root, it works with c = 0, and
    /// its 24 steps are only done when the set-point changes.
    pub fn ratio(&self, celsius: f32) -> f32 {
        // The ratio falls when the temperature rises: the low end is the warm one.
        let (mut warm, mut cold) = (0.03_f32, 0.95_f32);
        for _ in 0..24 {
            let middle = (warm + cold) / 2.0;
            match self.celsius(middle) {
                Some(t) if t < celsius => cold = middle,
                // Also taken for an unusable law. The result is then meaningless but the loop
                // ends; [`Self::is_sane`] has to be called first.
                _ => warm = middle,
            }
        }
        (warm + cold) / 2.0
    }

    /// Code of the 16-bit TEC DAC for a temperature: its reference is the one of the divider.
    pub fn dac_code(&self, celsius: f32) -> u16 {
        (self.ratio(celsius) * 65_536.0) as u16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At 25 degrees the thermistor equals the fixed resistor: the simplest check with a voltmeter.
    #[test]
    fn room_temperature_is_the_middle() {
        let ntc = Thermistor::from_beta(10_000.0, 3_950.0);
        assert!((ntc.celsius(0.5).unwrap() - 25.0).abs() < 0.01);
        assert!(ntc.dac_code(25.0).abs_diff(32_768) < 8);
    }

    /// The set-point uses one direction, the display the other: a difference would look like an
    /// error of regulation.
    #[test]
    fn both_directions_agree() {
        // Coefficients of a common 10k thermistor, with a cubic term.
        // The three terms are used here: with a beta law alone, an error on the cubic one is
        // invisible.
        let ntc = Thermistor {
            a: 1.129_24e-3,
            b: 2.341_08e-4,
            c: 8.775_5e-8,
        };
        assert!(ntc.is_sane());
        for t in [-5.0, 10.0, 25.0, 40.0, 55.0] {
            assert!((ntc.celsius(ntc.ratio(t)).unwrap() - t).abs() < 0.01);
        }
    }

    /// A value here, whatever it is, would be used to heat or to cool.
    #[test]
    fn broken_sensors_give_nothing() {
        let ntc = Thermistor::from_beta(10_000.0, 3_950.0);
        assert_eq!(ntc.celsius(0.999), None);
        assert_eq!(ntc.celsius(0.001), None);
        assert_eq!(ntc.celsius(f32::NAN), None);
    }

    /// The cell may have another thermistor than the 10k of the lasers.
    #[test]
    fn other_resistances_are_accepted_when_measurable() {
        assert!(Thermistor::from_beta(10_000.0, 3_435.0).covers(0.0, 80.0));
        assert!(Thermistor::from_beta(5_000.0, 3_950.0).covers(0.0, 80.0));
        // Too high or too low for the fixed resistor of the board, then a wrong sign.
        assert!(!Thermistor::from_beta(100_000.0, 3_950.0).covers(0.0, 80.0));
        assert!(!Thermistor::from_beta(500.0, 3_950.0).covers(5.0, 75.0));
        assert!(!Thermistor::from_beta(10_000.0, -3_950.0).covers(5.0, 75.0));
        assert!(
            !Thermistor {
                a: f32::NAN,
                b: 0.0,
                c: 0.0
            }
            .covers(5.0, 75.0)
        );
    }

    /// These laws can come from a key filled by hand.
    #[test]
    fn a_wrong_law_is_refused() {
        assert!(
            !Thermistor {
                a: 0.0,
                b: 0.0,
                c: 0.0
            }
            .is_sane()
        );
        assert!(!Thermistor::from_beta(10_000.0, -3_950.0).is_sane());
        assert!(
            !Thermistor {
                a: f32::NAN,
                b: 0.0,
                c: 0.0
            }
            .is_sane()
        );
    }
}

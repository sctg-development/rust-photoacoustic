// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Conversions between converter codes and physical units.
//!
//! Every constant comes from a resistor of `hardware/laser-smart`; the references are given so
//! that a change of the schematic can be followed here. The values are nominal: no calibration
//! is applied yet, so expect about 1 % on the currents. The load of R5 on the DAC (0.06 %) is left out.

use serde::{Deserialize, Serialize};

/// R345, in ohms: the only part to change for another modulation range.
///
/// It must be the value soldered on the board, else every modulation current is wrong. A smaller
/// resistor than this one gives more current than the program believes, so its limits no longer
/// protect the laser. See `hardware/laser-smart/doc/modulation.md`.
const R345_OHMS: f32 = 3_900.0;
/// R6, which holds the modulation input at zero when nothing drives it.
const R6_OHMS: f32 = 3_900.0;
/// R24 and R25, the two inputs of the summing node.
const SUMMING_OHMS: f32 = 120_000.0;
/// Peak voltage of the audio DAC at full scale: 2.1 V rms.
const MODULATION_DAC_V: f32 = 2.1 * core::f32::consts::SQRT_2;

/// Position of the jumpers JP2 (set-point) and JP4 (read-back), which must be the same.
///
/// The processor cannot read the jumpers. The range is written in the laser key, and
/// [`crate::controller`] compares the measured current with the requested one. This check does
/// NOT see both jumpers wrong together: the two errors cancel (0.0602 x 18.45 is close to
/// 0.198 x 5.556). Only the resistor of the laser key protects the laser in that case.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Range {
    /// R100 and R108: 0.30 A at full scale, for laser diodes.
    Low,
    /// R101 and R109: 0.99 A at full scale, for quantum cascade lasers.
    High,
}

impl Range {
    /// Laser current for 1 V on I_MOY_LASER, in amperes.
    ///
    /// Summing node: R24 from the set-point, R25 from the modulation, and the resistor of the
    /// range to ground. Seen from R25, the silent audio DAC puts R345 in parallel with R6. R23 = 1 ohm turns the volts into amperes.
    fn amps_per_volt(self) -> f32 {
        let load = match self {
            Range::Low => 8_200.0,
            Range::High => 39_000.0,
        };
        let source = R345_OHMS * R6_OHMS / (R345_OHMS + R6_OHMS);
        let (set, modulation) = (1.0 / SUMMING_OHMS, 1.0 / (SUMMING_OHMS + source));
        set / (set + modulation + 1.0 / load)
    }

    /// Volts on I_READ_LAS for 1 A in the laser: 1 ohm x (1 + R1 / R108 or R109).
    fn readback_volts_per_amp(self) -> f32 {
        match self {
            Range::Low => 1.0 + 82.0 / 4.7,
            Range::High => 1.0 + 82.0 / 18.0,
        }
    }

    /// Highest mean current that the set-point DAC can ask for, in microamperes.
    pub fn full_scale_ua(self) -> u32 {
        (self.amps_per_volt() * LASER_REFERENCE_V * 1e6) as u32
    }

    /// Peak modulation current when the audio DAC is at full scale, in microamperes.
    ///
    /// R345 and R6 divide the voltage of the DAC before R25.
    pub fn modulation_full_scale_ua(self) -> u32 {
        let divided = MODULATION_DAC_V * R6_OHMS / (R345_OHMS + R6_OHMS);
        // Same gain as the set-point, except for the source resistance in series with R25.
        let source = R345_OHMS * R6_OHMS / (R345_OHMS + R6_OHMS);
        let gain = self.amps_per_volt() * SUMMING_OHMS / (SUMMING_OHMS + source);
        (divided * gain * 1e6) as u32
    }
}

/// Reference of the laser DAC: U41.
const LASER_REFERENCE_V: f32 = 5.0;
/// VREF1, reference of the TEC: only used where the ratio does not cancel it.
const TEC_REFERENCE_V: f32 = 2.5;
/// Gain of U12: 1 + R36 / R10.
const ERROR_GAIN: f32 = 1.0 + 9.09;

/// Code of the 16-bit laser DAC for a mean current. Rounds down and stops at full scale.
pub fn laser_code(range: Range, current_ua: u32) -> u16 {
    let volts = current_ua as f32 * 1e-6 / range.amps_per_volt();
    // The cast saturates: a request above full scale never wraps to a small or large code.
    (volts / LASER_REFERENCE_V * 65_536.0) as u16
}

/// Fraction (Q31) of the full scale of the audio DAC for a peak modulation current.
pub fn modulation_q31(range: Range, peak_ua: u32) -> i32 {
    let ratio = peak_ua as f32 / range.modulation_full_scale_ua() as f32;
    (ratio.min(1.0) * i32::MAX as f32) as i32
}

/// Gain of the ADS1115 used on every input: +/-4.096 V, 125 microvolts per code.
///
/// The inputs stop near 3.3 V, the supply of the chip, so the end of the scale is never reached.
const ADC_UV_PER_CODE: f32 = 125.0;

/// Highest code that is a real measurement: 3.25 V. Above it the input is limited by the supply.
pub const ADC_SATURATED: i16 = 26_000;

/// Input voltage of an ADS1115 in volts.
fn adc_volts(code: i16) -> f32 {
    // A small negative code is only the offset of the chip: no signal of this board is negative.
    f32::from(code.max(0)) * ADC_UV_PER_CODE * 1e-6
}

/// Laser current from the code of U331 input 0, in microamperes.
pub fn laser_current_ua(range: Range, code: i16) -> u32 {
    (adc_volts(code) / 0.6 / range.readback_volts_per_amp() * 1e6) as u32
}

/// Magnitude of the TEC current from the code of U331 input 2, in microamperes.
///
/// U11 gives 10 x 0.05 ohm (R33 with R64), U6 multiplies by 4, and the divider R39 + R335, R336
/// gives 15 / 26. The direction comes from the H/C signal.
pub fn tec_current_ua(code: i16) -> u32 {
    (adc_volts(code) * (26.0 / 15.0) / (10.0 * 0.05 * 4.0) * 1e6) as u32
}

/// Dividers of the voltages, as (upper + lower) / lower.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voltage {
    /// +12V and laser supply: 39k over 10k.
    Supply,
    /// Wires of the laser: 15k over 10k, then 10k over 15k which loads the first one.
    LaserWire,
    /// 5 V: 10k over 10k.
    Logic,
}

/// Real voltage of a signal in millivolts from the code of its input.
pub fn voltage_mv(kind: Voltage, code: i16) -> u32 {
    let factor = match kind {
        Voltage::Supply => 4.9,
        // Lower part: 10k in parallel with 25k = 7.143k, then 15/25 of it.
        Voltage::LaserWire => (15_000.0 + 7_142.9) / 7_142.9 * (25.0 / 15.0),
        Voltage::Logic => 2.0,
    };
    (adc_volts(code) * factor * 1_000.0) as u32
}

/// Ratio of the thermistor divider (Q16) that the regulation really has now.
///
/// DELTA_T is VREF1 + 10.09 x (thermistor - set-point), and the set-point is a fraction of the
/// same VREF1. Returns `None` when the amplifier is saturated: the temperature is then more than
/// a few degrees away and only the direction is known.
pub fn tec_ratio(set_code: u16, delta_t: i16) -> Option<f32> {
    let volts = adc_volts(delta_t) / 0.6;
    // U12 works between 0 and 5 V. Near its ends its output says nothing any more.
    if !(0.15..=4.85).contains(&volts) || delta_t >= ADC_SATURATED {
        return None;
    }
    let error = (volts - TEC_REFERENCE_V) / ERROR_GAIN / TEC_REFERENCE_V;
    Some(f32::from(set_code) / 65_536.0 + error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32, tolerance: f32) {
        assert!((a - b).abs() <= tolerance, "{a} is not {b}");
    }

    #[test]
    fn full_scales_match_the_schematic() {
        // Values written on the sheet of the current source: 0.30 A and 0.99 A. Those of the
        // modulation are in the table of modulation.md, computed apart from this program.
        near(Range::Low.full_scale_ua() as f32, 301_000.0, 1_500.0);
        near(Range::High.full_scale_ua() as f32, 988_000.0, 1_000.0);
        near(
            Range::High.modulation_full_scale_ua() as f32,
            288_700.0,
            300.0,
        );
        near(
            Range::Low.modulation_full_scale_ua() as f32,
            87_900.0,
            100.0,
        );
    }

    #[test]
    fn a_too_high_request_saturates() {
        assert_eq!(laser_code(Range::Low, 5_000_000), u16::MAX);
        assert_eq!(laser_code(Range::High, 0), 0);
        assert_eq!(modulation_q31(Range::Low, u32::MAX), i32::MAX);
    }

    #[test]
    fn current_goes_through_both_chains() {
        // 100 mA in the high range: 0.5556 V on I_READ_LAS, 0.3333 V on the ADC.
        near(
            laser_current_ua(Range::High, 2_667) as f32,
            100_000.0,
            200.0,
        );
        // 1 A in the TEC: 2 V on I_READ_TEC, 1.154 V on the ADC.
        near(tec_current_ua(9_231) as f32, 1_000_000.0, 1_000.0);
        assert_eq!(laser_current_ua(Range::Low, -3), 0);
    }

    #[test]
    fn both_jumpers_wrong_cannot_be_seen() {
        // Documents a real limit of the board, so that nobody believes the software covers it.
        let low = Range::Low.amps_per_volt() * Range::Low.readback_volts_per_amp();
        let high = Range::High.amps_per_volt() * Range::High.readback_volts_per_amp();
        near(low / high, 1.0, 0.02);
    }

    #[test]
    fn voltages() {
        near(voltage_mv(Voltage::Supply, 19_592) as f32, 12_000.0, 5.0);
        // 0.194 V for 1 V, the figure of the schematic.
        near(
            voltage_mv(Voltage::LaserWire, 8_000) as f32,
            1_000.0 / 0.1935,
            15.0,
        );
        near(voltage_mv(Voltage::Logic, 20_000) as f32, 5_000.0, 1.0);
    }

    #[test]
    fn tec_ratio_follows_the_error() {
        // 1.5 V on the ADC is 2.5 V on DELTA_T: no error.
        near(tec_ratio(32_768, 12_000).unwrap(), 0.5, 1e-4);
        assert!(tec_ratio(32_768, 14_000).unwrap() > 0.5);
        assert_eq!(tec_ratio(32_768, 100), None);
        assert_eq!(tec_ratio(32_768, 26_100), None);
    }
}

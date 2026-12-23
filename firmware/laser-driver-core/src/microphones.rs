// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Settings of the converter of the two microphones (U451, PCM1865).
//!
//! The converter needs little: which inputs to listen to, and a gain for each. It finds its clocks
//! by itself from the bit clock of the modulation DAC, so nothing here depends on the sample rate.
//!
//! The numbers come from chapter 13 of its data sheet (`hardware/doc/resources`), whose names of
//! registers are kept. Everything is on page 0. The chip is never reset by the program: all the
//! registers that matter are written, and a restart of the processor only finds its own values.

use crate::protocol::{MicrophoneState, Refusal};

/// I2C address with the pin AD on ground.
pub const ADDRESS: u16 = 0x4a;
/// Gains accepted by the board, in half decibels: -12 to +32 dB. The chip goes up to 40 dB, but
/// only by multiplying the numbers after the conversion, which adds noise and nothing else.
const GAINS_HALF_DB: core::ops::RangeInclusive<i8> = -24..=64;
/// Gains at each start, 20 dB: a normal speaking voice near the microphones does not reach full
/// scale, and the noise of the converter is already small. The host sets the right ones.
pub const START_GAINS_HALF_DB: [i8; 2] = [40, 40];

/// `PGA_VAL_CH1_L`: gain of microphone A. The next register is the one of microphone B.
const GAIN: u8 = 0x01;
/// `ADC1_INPUT_SEL_L`: input of microphone A. The next register is the one of microphone B.
const INPUT: u8 = 0x06;
/// Value of [`INPUT`] for a differential microphone on the pair of pins 1 (left) or 2 (right).
/// Bit 6 is reserved and must be written as 1.
const DIFFERENTIAL: u8 = 0x50;
/// Same register, nothing connected.
const DISCONNECTED: u8 = 0x40;
/// Values that mean a good reception of the clocks: state "run", rate "32 to 48 kHz", and 64 bits
/// per frame in the high half of the last one.
const RUNNING: [u8; 3] = [0x0f, 0x03, 0x30];

/// Registers to read, in this order, for [`check`].
///
/// The first four tell whether the chip still has its settings: it loses them when its supply
/// fails, and would then listen to the wrong inputs without any other sign.
pub const CHECKED: [u8; 7] = [GAIN, GAIN + 1, INPUT, INPUT + 1, 0x72, 0x73, 0x74];

/// What the registers of [`CHECKED`] mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// Send [`setup`]: the chip has just started, or a gain has changed.
    ToConfigure,
    /// The settings are there, the result is the state to show.
    Configured(MicrophoneState),
}

/// Refuses gains that the converter does not have, before anything is changed.
pub fn check_gains(gains_half_db: [i8; 2]) -> Result<(), Refusal> {
    if gains_half_db
        .iter()
        .all(|gain| GAINS_HALF_DB.contains(gain))
    {
        Ok(())
    } else {
        Err(Refusal::OutOfRange)
    }
}

/// Registers and values to write, in this order.
pub fn setup(gains_half_db: [i8; 2]) -> [[u8; 2]; 9] {
    // The chip also counts in half decibels, in two's complement: only the type changes.
    let [a, b] = gains_half_db.map(|gain| gain as u8);
    [
        // Page 0, where all the others are.
        [0x00, 0x00],
        // The second pair of converters is not used. At the start it listens to pins that belong
        // to our microphones, and would load them.
        [0x08, DISCONNECTED],
        [0x09, DISCONNECTED],
        [INPUT, DIFFERENTIAL],
        [INPUT + 1, DIFFERENTIAL],
        // I2S, 24 bits: what `sound` expects. Already so at the start, written because a wrong
        // format would give a signal that looks like noise.
        [0x0b, 0x44],
        // Independent gains, changed by small steps, no automatic change when the sound is too
        // loud: the concentration is computed from the amplitude, so nobody else may touch it.
        [0x05, 0x86],
        [GAIN, a],
        [GAIN + 1, b],
    ]
}

/// Interprets the values of the registers [`CHECKED`].
pub fn check(values: [u8; CHECKED.len()], gains_half_db: [i8; 2]) -> Check {
    let [gain_a, gain_b, input_a, input_b, state, rate, ratio] = values;
    let [a, b] = gains_half_db.map(|gain| gain as u8);
    if [gain_a, gain_b, input_a, input_b] != [a, b, DIFFERENTIAL, DIFFERENTIAL] {
        return Check::ToConfigure;
    }
    // The other bits are reserved, or about a clock pin that is not wired.
    let running = [state & 0x0f, rate & 0x07, ratio & 0x70] == RUNNING;
    Check::Configured(if running {
        MicrophoneState::Running
    } else {
        MicrophoneState::Starting
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Registers of a chip, as they are after its supply rises (reset values of the data sheet).
    fn new_chip() -> [u8; 256] {
        let mut registers = [0; 256];
        for (register, value) in [
            (0x05, 0x86),
            (0x06, 0x41),
            (0x07, 0x41),
            (0x08, 0x42),
            (0x09, 0x42),
            (0x0b, 0x44),
        ] {
            registers[register] = value;
        }
        registers
    }

    /// Answer of the chip to a reading of all the registers of [`CHECKED`].
    fn read(registers: &[u8; 256]) -> [u8; CHECKED.len()] {
        CHECKED.map(|register| registers[usize::from(register)])
    }

    /// The whole life of the converter: found empty, configured, then locked on the clocks.
    #[test]
    fn a_new_chip_is_configured_then_waits_for_its_clocks() {
        let gains = [64, -24];
        let mut chip = new_chip();
        assert_eq!(check(read(&chip), gains), Check::ToConfigure);
        for [register, value] in setup(gains) {
            chip[usize::from(register)] = value;
        }
        // 32 dB and -12 dB, as in the table of the data sheet.
        assert_eq!([chip[1], chip[2]], [0x40, 0xe8]);
        let starting = Check::Configured(MicrophoneState::Starting);
        assert_eq!(check(read(&chip), gains), starting);
        // Run, 48 kHz range, 64 bit clocks per frame, no system clock.
        [chip[0x72], chip[0x73], chip[0x74]] = [0x0f, 0x03, 0x30];
        let running = Check::Configured(MicrophoneState::Running);
        assert_eq!(check(read(&chip), gains), running);
        // Another gain asked by the host is a reason to write again.
        assert_eq!(check(read(&chip), [0, 0]), Check::ToConfigure);
        // A wrong number of clocks per frame shifts the bits: not a valid sound.
        chip[0x74] = 0x20;
        assert_eq!(check(read(&chip), gains), starting);
    }

    /// The limits of the chip that keep a meaning for a measurement.
    #[test]
    fn gains_are_limited() {
        for gains in [[-24, 64], START_GAINS_HALF_DB] {
            assert_eq!(check_gains(gains), Ok(()));
        }
        for gains in [[0, 65], [-25, 0]] {
            assert_eq!(check_gains(gains), Err(Refusal::OutOfRange));
        }
    }
}

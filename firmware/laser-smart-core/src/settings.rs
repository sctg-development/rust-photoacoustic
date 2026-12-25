// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Settings of the board that do not belong to a laser: the thermistors of the gas cell.
//!
//! The laser key describes the thermistor of the laser, because it travels with it. The cell has
//! no key, so the board itself remembers which sensors are fixed on it, in the last block of its
//! program memory. A new program does not erase them.
//!
//! There is no default value. A wrong law gives a temperature that looks right but is several
//! degrees away, so an unknown sensor stops the regulation until somebody gives its model.
//!
//! The three coefficients are stored rather than R25 and beta: they are what the computation uses,
//! and both forms of data sheet can be converted to them.
//!
//! Layout, little endian: magic (4), version (1), padding (1), then for the cell and for the hot
//! side the model (16) and the law (3 x 4), and the CRC-16 (2). Total: 64 bytes.

use crate::cell::{CELL_LIMIT_C, SINK_LIMIT_C};
use crate::link::crc16;
use crate::protocol::Refusal;
use crate::thermistor::Thermistor;
use serde::{Deserialize, Serialize};

/// Size of the stored settings.
pub const SETTINGS_BYTES: usize = 64;
/// First bytes of the block; an erased memory reads as `ff`.
const MAGIC: [u8; 4] = *b"LSET";
/// Version of the layout.
const VERSION: u8 = 1;
/// Size of one sensor.
const SENSOR_BYTES: usize = 28;
/// Coldest temperature that both sensors must be able to measure.
const COLDEST_C: f32 = 0.0;

/// One thermistor of the cell.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sensor {
    /// Reference of the manufacturer in ASCII, padded with zeros. Only for the reader: the
    /// board does not know any model by its name.
    pub model: [u8; 16],
    /// Law of this model, from its data sheet.
    pub law: Thermistor,
}

/// Both thermistors of the cell. They may be different models.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellSensors {
    /// On the cell itself.
    pub cell: Sensor,
    /// On the hot side of the Peltier.
    pub sink: Sensor,
}

impl CellSensors {
    /// Checks that both laws cover the whole range, up to the limits that must stop the power.
    ///
    /// The names are not checked: a wrong one misleads a reader, but has no effect on the power.
    ///
    /// # Errors
    /// [`Refusal::OutOfRange`] when a limit could be passed without being measured.
    pub fn check(&self) -> Result<(), Refusal> {
        // Five degrees more, because a limit has to be seen as passed and not only reached.
        let ok = self.cell.law.covers(COLDEST_C, CELL_LIMIT_C + 5.0)
            && self.sink.law.covers(COLDEST_C, SINK_LIMIT_C + 5.0);
        if ok { Ok(()) } else { Err(Refusal::OutOfRange) }
    }

    /// Writes the content of the memory.
    pub fn encode(&self) -> [u8; SETTINGS_BYTES] {
        // The padding stays at zero, so the same settings always give the same bytes.
        let mut out = [0; SETTINGS_BYTES];
        out[..4].copy_from_slice(&MAGIC);
        out[4] = VERSION;
        for (place, sensor) in out[6..]
            .chunks_mut(SENSOR_BYTES)
            .zip([self.cell, self.sink])
        {
            place[..16].copy_from_slice(&sensor.model);
            place[16..20].copy_from_slice(&sensor.law.a.to_le_bytes());
            place[20..24].copy_from_slice(&sensor.law.b.to_le_bytes());
            place[24..28].copy_from_slice(&sensor.law.c.to_le_bytes());
        }
        // Last, because it covers everything before it.
        let crc = crc16(&out[..SETTINGS_BYTES - 2]);
        out[SETTINGS_BYTES - 2..].copy_from_slice(&crc.to_le_bytes());
        out
    }

    /// Reads the content of the memory. `None` when nothing valid was ever stored.
    ///
    /// The reasons are not distinguished, unlike for a key: the cure is always to write again.
    pub fn decode(bytes: &[u8; SETTINGS_BYTES]) -> Option<Self> {
        // All of this before any number is used: random bytes can be a plausible law.
        let crc = u16::from_le_bytes([bytes[SETTINGS_BYTES - 2], bytes[SETTINGS_BYTES - 1]]);
        if bytes[..4] != MAGIC || bytes[4] != VERSION || crc16(&bytes[..SETTINGS_BYTES - 2]) != crc
        {
            return None;
        }
        let sensor = |at: usize| {
            let mut model = [0; 16];
            model.copy_from_slice(&bytes[at..at + 16]);
            let word = |k: usize| {
                f32::from_le_bytes([
                    bytes[at + k],
                    bytes[at + k + 1],
                    bytes[at + k + 2],
                    bytes[at + k + 3],
                ])
            };
            Sensor {
                model,
                law: Thermistor {
                    a: word(16),
                    b: word(20),
                    c: word(24),
                },
            }
        };
        let sensors = Self {
            cell: sensor(6),
            sink: sensor(6 + SENSOR_BYTES),
        };
        // Checked again here, although it was checked before the writing.
        // A program with other limits may refuse what an older one accepted.
        sensors.check().ok().map(|()| sensors)
    }
}

/// Two different and ordinary sensors, for the tests of every module.
#[cfg(test)]
pub(crate) fn sample() -> CellSensors {
    CellSensors {
        cell: Sensor {
            model: *b"TEST-10K-3950\0\0\0",
            law: Thermistor::from_beta(10_000.0, 3_950.0),
        },
        sink: Sensor {
            model: *b"TEST-10K-3435\0\0\0",
            law: Thermistor::from_beta(10_000.0, 3_435.0),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two sensors are different, so an exchange would be seen.
    #[test]
    fn round_trip() {
        assert_eq!(CellSensors::decode(&sample().encode()), Some(sample()));
    }

    /// Every single bit counts: a changed coefficient would give a temperature that looks right.
    /// This also covers a power cut during the writing, or a block that was never written.
    #[test]
    fn damaged_or_empty_memory_gives_nothing() {
        assert_eq!(CellSensors::decode(&[0xff; SETTINGS_BYTES]), None);
        for at in 0..SETTINGS_BYTES {
            let mut bytes = sample().encode();
            bytes[at] ^= 1;
            assert_eq!(CellSensors::decode(&bytes), None, "byte {at}");
        }
    }

    /// A sensor that cannot see the limit of 75 degrees would let the cell overheat.
    #[test]
    fn a_sensor_that_does_not_cover_the_range_is_refused() {
        for wrong in [
            Thermistor::from_beta(1_000.0, 3_950.0),
            Thermistor::from_beta(10_000.0, -1.0),
        ] {
            // Only one of the two is wrong, which must be enough.
            let mut sensors = sample();
            sensors.sink.law = wrong;
            assert_eq!(sensors.check(), Err(Refusal::OutOfRange));
            assert_eq!(CellSensors::decode(&sensors.encode()), None);
        }
    }
}

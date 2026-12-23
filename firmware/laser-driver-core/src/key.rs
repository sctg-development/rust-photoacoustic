// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Memory of the laser key (DS2431, 128 bytes): the limits of a laser travel with its cable.
//!
//! The resistors of the key are the real protection and act without any program. This memory
//! completes them: it gives finer limits, the thermistor and the supply voltage of the laser. A
//! key that cannot be read or that is not coherent keeps the laser off; no default is guessed.
//!
//! Layout, little endian: magic (4), version (1), range (1), serial (12), mean limit (4), peak
//! limit (4), supply min (2), supply max (2), temperature min, max, default (3 x 4), thermistor
//! (3 x 4), padding (4), CRC-16 (2). Total: 60 bytes; the other bytes are free.
//!
//! To prepare a key: take the limits from the data sheet of the laser, not from the values used in
//! an old analyser; choose the resistors with the formulas of `work/sheet_key.py` a little above
//! these limits; write the memory with the board, then read it again. The program limit must always
//! be reached before the hardware one, otherwise a normal ramp trips the latch.
//!
//! To change the layout: raise `VERSION`, and keep the reading of the old one, because the keys
//! already fixed to lasers cannot all be written again on the same day.
//!
//! The serial number is only information for the host: no rule depends on it.

use crate::link::crc16;
use crate::scale::Range;
use crate::thermistor::Thermistor;
use serde::{Deserialize, Serialize};

/// Bytes used in the memory.
pub const KEY_BYTES: usize = 60;
/// First bytes, so that the memory of another product is not taken for a laser key.
const MAGIC: [u8; 4] = *b"LKEY";
/// Version of the layout.
const VERSION: u8 = 1;

/// Limits and data of one laser. Built by the host, checked here before any use.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LaserKey {
    /// Serial number of the laser, in ASCII, padded with zeros.
    pub serial: [u8; 12],
    /// Position that JP2 and JP4 must have.
    pub range: Range,
    /// Highest mean current allowed.
    pub max_mean_ua: u32,
    /// Highest instantaneous current allowed, modulation included.
    pub max_peak_ua: u32,
    /// Lowest acceptable laser supply (SW1): below it the current cannot be reached.
    pub supply_min_mv: u16,
    /// Highest acceptable laser supply. Protects a 2 V diode from the setting of a 12 V laser.
    pub supply_max_mv: u16,
    /// Lowest temperature of the laser.
    pub min_mk: i32,
    /// Highest temperature of the laser.
    pub max_mk: i32,
    /// Usual temperature of the laser.
    pub default_mk: i32,
    /// Thermistor inside the housing of the laser.
    pub thermistor: Thermistor,
}

/// Reason to refuse a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyError {
    /// No answer on the one-wire line.
    Missing,
    /// Not the memory of a laser key, or a version that this program does not know.
    Unknown,
    /// Damaged content.
    Checksum,
    /// The content is readable but contradicts itself or the board.
    Incoherent,
}

impl LaserKey {
    /// Checks that the limits make sense together and that the hardware can respect them.
    ///
    /// # Errors
    /// [`KeyError::Incoherent`] when any of the values cannot be right.
    pub fn check(&self) -> Result<(), KeyError> {
        // Window of U11: outside 0.2 x to 0.84 x VREF1 on the thermistor it reports a fault and
        // keeps it until the 12 V is removed. A set-point there would lock the board.
        // Both ends are converted, because the ratio falls when the temperature rises.
        let ends = [self.min_mk, self.max_mk].map(|mk| self.thermistor.ratio(mk as f32 / 1_000.0));
        let coherent = self.thermistor.is_sane()
            && ends.iter().all(|ratio| (0.22..=0.81).contains(ratio))
            // An empty range would refuse every order, without saying why.
            && self.min_mk < self.max_mk
            && (self.min_mk..=self.max_mk).contains(&self.default_mk)
            && self.max_mean_ua > 0
            && self.max_mean_ua <= self.max_peak_ua
            && self.max_mean_ua <= self.range.full_scale_ua()
            // 1.5 A: the hardware limit cannot be set higher (sheet of the laser key).
            && self.max_peak_ua <= 1_500_000
            && self.supply_min_mv < self.supply_max_mv
            // The range of SW1, with a margin: outside it no position could ever be right.
            && self.supply_min_mv >= 2_500
            && self.supply_max_mv <= 14_500;
        if coherent {
            Ok(())
        } else {
            Err(KeyError::Incoherent)
        }
    }

    /// Writes the content of the memory.
    pub fn encode(&self) -> [u8; KEY_BYTES] {
        let mut out = [0; KEY_BYTES];
        // Written field by field and not by a serializer: these bytes live for years in a key, and
        // must not depend on the version of a library.
        let mut at = 0;
        let mut put = |bytes: &[u8]| {
            out[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        };
        put(&MAGIC);
        // The version is read before the checksum: a future layout may have another length.
        put(&[VERSION, matches!(self.range, Range::High) as u8]);
        put(&self.serial);
        put(&self.max_mean_ua.to_le_bytes());
        put(&self.max_peak_ua.to_le_bytes());
        put(&self.supply_min_mv.to_le_bytes());
        put(&self.supply_max_mv.to_le_bytes());
        for value in [self.min_mk, self.max_mk, self.default_mk] {
            put(&value.to_le_bytes());
        }
        for value in [self.thermistor.a, self.thermistor.b, self.thermistor.c] {
            put(&value.to_le_bytes());
        }
        let crc = crc16(&out[..KEY_BYTES - 2]);
        out[KEY_BYTES - 2..].copy_from_slice(&crc.to_le_bytes());
        out
    }

    /// Reads and checks the content of the memory.
    ///
    /// # Errors
    /// See [`KeyError`]. The laser must stay off for any of them.
    pub fn decode(bytes: &[u8; KEY_BYTES]) -> Result<Self, KeyError> {
        if bytes[..4] != MAGIC || bytes[4] != VERSION {
            return Err(KeyError::Unknown);
        }
        // The order of the checks gives the most useful reason: "damaged" would be misleading for
        // the memory of another product.
        let crc = u16::from_le_bytes([bytes[KEY_BYTES - 2], bytes[KEY_BYTES - 1]]);
        if crc16(&bytes[..KEY_BYTES - 2]) != crc {
            return Err(KeyError::Checksum);
        }
        // The positions are those of the table at the top of this file.
        let word = |at: usize| [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
        let mut serial = [0; 12];
        serial.copy_from_slice(&bytes[6..18]);
        let key = Self {
            serial,
            // No default for an unknown value: it would choose between 0.3 A and 1 A at random.
            range: match bytes[5] {
                0 => Range::Low,
                1 => Range::High,
                _ => return Err(KeyError::Incoherent),
            },
            max_mean_ua: u32::from_le_bytes(word(18)),
            max_peak_ua: u32::from_le_bytes(word(22)),
            supply_min_mv: u16::from_le_bytes([bytes[26], bytes[27]]),
            supply_max_mv: u16::from_le_bytes([bytes[28], bytes[29]]),
            min_mk: i32::from_le_bytes(word(30)),
            max_mk: i32::from_le_bytes(word(34)),
            default_mk: i32::from_le_bytes(word(38)),
            thermistor: Thermistor {
                a: f32::from_le_bytes(word(42)),
                b: f32::from_le_bytes(word(46)),
                c: f32::from_le_bytes(word(50)),
            },
        };
        key.check()?;
        Ok(key)
    }
}

/// Key of an imaginary diode, for the tests of every module.
#[cfg(test)]
pub(crate) fn sample() -> LaserKey {
    LaserKey {
        // The values are those of an ordinary fibre diode, but of no real product.
        serial: *b"DUMMY-000001",
        range: Range::Low,
        max_mean_ua: 120_000,
        max_peak_ua: 150_000,
        supply_min_mv: 3_300,
        supply_max_mv: 4_200,
        min_mk: 15_000,
        max_mk: 35_000,
        default_mk: 25_000,
        thermistor: Thermistor::from_beta(10_000.0, 3_950.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compares every field, floating point ones included: they are copied bit by bit.
    #[test]
    fn round_trip() {
        assert_eq!(LaserKey::decode(&sample().encode()), Ok(sample()));
    }

    /// A worn contact or a removal during the writing gives a partly wrong content. Each byte is
    /// damaged in turn, checksum included.
    #[test]
    fn any_damaged_byte_is_seen() {
        let good = sample().encode();
        for at in 0..KEY_BYTES {
            let mut bad = good;
            bad[at] ^= 0x10;
            assert!(LaserKey::decode(&bad).is_err(), "byte {at}");
        }
        // An erased memory and a short circuit of the line.
        assert_eq!(LaserKey::decode(&[0xff; KEY_BYTES]), Err(KeyError::Unknown));
        assert_eq!(LaserKey::decode(&[0; KEY_BYTES]), Err(KeyError::Unknown));
    }

    /// These keys have a good checksum: they simulate a typing error of the person who prepares
    /// them, the only fault that a checksum cannot see.
    #[test]
    fn incoherent_limits_are_refused() {
        let breakers: [fn(&mut LaserKey); 8] = [
            |k| k.max_mean_ua = 0,
            |k| k.max_mean_ua = k.max_peak_ua + 1,
            |k| k.max_peak_ua = 2_000_000,
            |k| (k.max_mean_ua, k.max_peak_ua) = (400_000, 400_000),
            |k| k.supply_min_mv = k.supply_max_mv,
            |k| k.default_mk = 60_000,
            |k| k.max_mk = 90_000,
            |k| k.thermistor.b = -k.thermistor.b,
        ];
        for (i, spoil) in breakers.iter().enumerate() {
            let mut key = sample();
            spoil(&mut key);
            assert_eq!(
                LaserKey::decode(&key.encode()),
                Err(KeyError::Incoherent),
                "case {i}"
            );
        }
    }
}

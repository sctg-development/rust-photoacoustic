// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Framing of the messages on a serial line, the same on USB and on the UART of the analyser.
//!
//! A frame is `COBS(number, message, CRC-16)` followed by a zero. COBS removes the zeros of the
//! content, so a zero always is the end of a frame: a receiver that joins in the middle of a
//! message is synchronised again at the next one. The number is chosen by the host and copied
//! in the answer, so that a late answer is not taken for the one of the next question.
//!
//! Example, the question `Info` with the number 1:
//!
//! | Step | Bytes |
//! |---|---|
//! | number, message (variant 0) | `01 00` |
//! | with the CRC-16, low byte first | `01 00 lo hi` |
//! | after COBS, if the CRC has no zero | `02 01 03 lo hi` |
//! | on the line | `02 01 03 lo hi 00` |
//!
//! Why not a text protocol: a text is easier to read in a terminal, but it needs a parser, and a
//! digit changed by a disturbance remains a valid number. Here such a message is thrown away.
//!
//! Why no answer to a damaged frame: its number may be the damaged part, so the answer could be
//! taken for the one of another question. The host waits 100 ms, then asks again.
//!
//! The size of the frames is fixed at compile time, because the board has no memory allocator. When
//! a message grows over it, `the_largest_answers_fit` fails: raise `MAX_CONTENT`, which must stay
//! below 254 for the short form of COBS used here.
//!
//! The layers are independent: `Receiver` cuts the flow, `decode` checks one frame, and the control
//! task gives a meaning to the message. A new kind of line, a network for instance, only has to
//! bring bytes to the first one.
//!
//! The host side uses the same functions with the types exchanged: it encodes a `Request` and
//! decodes a `Response`.

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Largest content of a frame before COBS: number, message and CRC.
pub const MAX_CONTENT: usize = 128;
/// Largest frame on the line, with its final zero.
pub const MAX_FRAME: usize = MAX_CONTENT + 2;

/// CRC-16/CCITT-FALSE, bit by bit: 130 bytes at most, so a table is not worth its memory.
pub fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0xffff, |crc, byte| {
        (0..8).fold(crc ^ (u16::from(*byte) << 8), |crc, _| {
            if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            }
        })
    })
}

/// Writes a complete frame in `out` and returns its length, or `None` if it does not fit.
///
/// The buffer has the largest possible size, so the caller has no length to compute. `None` can
/// only happen with a message larger than the ones of [`crate::protocol`].
pub fn encode(number: u8, message: &impl Serialize, out: &mut [u8; MAX_FRAME]) -> Option<usize> {
    let mut content = [0; MAX_CONTENT];
    content[0] = number;
    let used = 1 + postcard::to_slice(message, &mut content[1..MAX_CONTENT - 2])
        .ok()?
        .len();
    let crc = crc16(&content[..used]);
    content[used..used + 2].copy_from_slice(&crc.to_le_bytes());
    // COBS: each group starts with the distance to the next zero. The content is shorter than
    // 254 bytes, so the long groups of the general algorithm cannot happen.
    // `group` is the place of the distance being counted, `at` the next free place.
    let (mut group, mut at) = (0, 1);
    for byte in &content[..used + 2] {
        if *byte == 0 {
            out[group] = (at - group) as u8;
            group = at;
        } else {
            out[at] = *byte;
        }
        at += 1;
    }
    out[group] = (at - group) as u8;
    out[at] = 0;
    Some(at + 1)
}

/// Reads one frame without its final zero. `None` for anything damaged or not understood.
///
/// The bytes come from a line that may carry anything, at any moment: every index is checked, and
/// no content can stop the program.
pub fn decode<T: DeserializeOwned>(frame: &[u8]) -> Option<(u8, T)> {
    let mut content = [0; MAX_CONTENT];
    // Places in the coded frame and in the decoded content.
    let (mut from, mut to) = (0, 0);
    while from < frame.len() {
        // A group of zero cannot exist. It then asks for a range that ends before its start, which
        // `get` refuses, so the loop always goes forward.
        let group = usize::from(frame[from]);
        let bytes = frame.get(from + 1..from + group)?;
        content
            .get_mut(to..to + bytes.len())?
            .copy_from_slice(bytes);
        to += bytes.len();
        from += group;
        // The zero replaced by the group, except the one that only ends the frame.
        if from < frame.len() {
            *content.get_mut(to)? = 0;
            to += 1;
        }
    }
    // A number, a message of one byte and the CRC are the least possible.
    // Nothing is interpreted before the checksum is verified.
    let body = content.get(..to.checked_sub(2)?)?;
    if to < 4 || crc16(body).to_le_bytes() != content[to - 2..to] {
        return None;
    }
    // The whole content must be used by the message.
    match postcard::take_from_bytes(&body[1..]) {
        Ok((message, [])) => Some((body[0], message)),
        // Bytes left: the sender has another version of the messages.
        _ => None,
    }
}

/// Cuts a flow of bytes into frames.
pub struct Receiver {
    /// Bytes of the present frame, still coded.
    buffer: [u8; MAX_FRAME],
    /// Number of bytes received in it.
    used: usize,
    /// The present frame is too long: ignore it up to its end.
    overflow: bool,
}

impl Default for Receiver {
    fn default() -> Self {
        Self::new()
    }
}

impl Receiver {
    /// Empty receiver.
    pub const fn new() -> Self {
        Self {
            buffer: [0; MAX_FRAME],
            used: 0,
            overflow: false,
        }
    }

    /// Adds one byte; returns the frame that it ends, if any.
    pub fn push(&mut self, byte: u8) -> Option<&[u8]> {
        // Everything is reset here, whatever happened before: the next frame starts clean. An
        // empty frame is not an error, some hosts send a zero first to clear the line.
        if byte == 0 {
            let used = core::mem::take(&mut self.used);
            let usable = !core::mem::take(&mut self.overflow) && used > 0;
            return usable.then(|| &self.buffer[..used]);
        }
        match self.buffer.get_mut(self.used) {
            Some(place) => {
                *place = byte;
                self.used += 1;
            }
            None => self.overflow = true,
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Request, Response, Status};

    /// Coded frame with its real length.
    fn frame(number: u8, message: &impl Serialize) -> Vec<u8> {
        let mut out = [0; MAX_FRAME];
        let used = encode(number, message, &mut out).expect("fits");
        out[..used].to_vec()
    }

    /// Value published for this checksum. Another program can then use an ordinary library.
    #[test]
    fn crc_reference() {
        assert_eq!(crc16(b"123456789"), 0x29b1);
    }

    /// Zeros are the difficult case of COBS: they are in the number, in the values and in the text
    /// of the key. Only the final one may remain on the line.
    #[test]
    fn round_trip_with_zeros() {
        for request in [
            Request::Info,
            Request::LaserOn { mean_ua: 0 },
            Request::WriteKey(crate::key::sample()),
        ] {
            let bytes = frame(0, &request);
            assert_eq!(bytes.iter().filter(|b| **b == 0).count(), 1);
            assert_eq!(decode(&bytes[..bytes.len() - 1]), Some((0, request)));
        }
    }

    /// Integers have a variable length in postcard: the largest values give the longest frames. A
    /// new field that makes them too long is found here and not on a board.
    #[test]
    fn the_largest_answers_fit() {
        let status = Status {
            uptime_ms: u32::MAX,
            laser_mk: Some(i32::MIN),
            set_ua: u32::MAX,
            current_ua: u32::MAX,
            laser_mv: u32::MAX,
            tec_ua: u32::MAX,
            laser_supply_mv: u32::MAX,
            input_mv: u32::MAX,
            logic_mv: u32::MAX,
            cell_mk: Some(i32::MIN),
            sink_mk: Some(i32::MIN),
            cell_drive: i16::MIN,
            ..Status::default()
        };
        assert!(frame(1, &Response::Status(status)).len() <= MAX_FRAME);
        assert!(frame(1, &Response::Key(Ok(crate::key::sample()))).len() <= MAX_FRAME);
        let sensors = Some(crate::settings::sample());
        assert!(frame(1, &Response::CellSensors(sensors)).len() <= MAX_FRAME);
        let microphones = crate::protocol::Microphones {
            lost_blocks: u32::MAX,
            ..Default::default()
        };
        assert!(frame(1, &Response::Microphones(microphones)).len() <= MAX_FRAME);
    }

    /// Every single bit of an order is changed in turn. None of the results may be accepted, since
    /// it could be another current.
    #[test]
    fn damage_is_seen() {
        let good = frame(7, &Request::TecOn { target_mk: 25_000 });
        for at in 0..good.len() - 1 {
            for bit in 0..8 {
                let mut bad = good[..good.len() - 1].to_vec();
                bad[at] ^= 1 << bit;
                assert_eq!(decode::<Request>(&bad), None, "byte {at} bit {bit}");
            }
        }
        // Lengths and groups that point outside the frame must not panic.
        for bytes in [&[][..], &[0], &[1], &[255, 1], &[1, 1, 1, 1, 1], &[2; 130]] {
            assert_eq!(decode::<Request>(bytes), None);
        }
    }

    /// Case of a host that opens the port at the wrong speed, then at the right one.
    #[test]
    fn receiver_finds_the_next_frame() {
        let mut receiver = Receiver::new();
        let mut flow = vec![0x55; 300]; // noise, far too long
        flow.push(0);
        flow.extend(frame(3, &Request::Status));
        let mut found = Vec::new();
        for byte in flow {
            if let Some(bytes) = receiver.push(byte) {
                found.push(decode::<Request>(bytes));
            }
        }
        assert_eq!(found, [Some((3, Request::Status))]);
    }
}

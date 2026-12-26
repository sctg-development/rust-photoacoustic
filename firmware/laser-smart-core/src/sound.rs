// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! The board as a USB sound card with three channels: microphone A, microphone B, reference.
//!
//! The analyser multiplies the sound by the reference (synchronous detection), so the three
//! channels must belong to the same instant. They are joined here, frame by frame, and never
//! travel separately afterwards: a frame may be lost on the way, but not one channel alone.
//!
//! The clock of the board is the master, because it also makes the light. The computer has another
//! clock and asks for a packet at each of its own milliseconds: [`Pacer`] chooses how many frames
//! to give so that neither side ever waits.

use crate::synth::SAMPLE_RATE;

/// Channels of the sound card.
pub const CHANNELS: usize = 3;
/// One instant: a sample of 32 bits for each channel, lowest byte first, as USB wants them.
///
/// The converter gives 24 bits. They travel in 32 because the usual sound libraries of Linux have
/// no direct format for samples of three bytes.
pub type Frame = [[u8; 4]; CHANNELS];
/// Frames in a block, the unit that the modulation task gives: 2.7 ms.
pub const BLOCK_FRAMES: usize = 128;
/// Blocks between the modulation task and the USB port, one of which is being written. A computer
/// may forget the board for 10 ms without any loss.
pub const BLOCKS: usize = 8;
/// Largest number of frames in a packet: 46.875 on average, one more to catch up.
pub const PACKET_FRAMES: usize = 48;
/// Largest packet in bytes.
pub const PACKET_BYTES: u16 = (PACKET_FRAMES * size_of::<Frame>()) as u16;
/// Below this number of waiting frames the packets become shorter, to let the reserve grow.
const LOW_FRAMES: usize = 96;
/// Above this one they become longer.
const HIGH_FRAMES: usize = 256;

/// Delay of the filter inside the converter, in frames. The reference receives the same one: the
/// phase measured by the analyser then hardly changes with the frequency of the modulation.
const CONVERTER_DELAY: u32 = 30;
/// Level of the reference: half of the full scale, far from any clipping.
const REFERENCE: i32 = 1 << 30;

/// Makes the frames from the words received from the converter.
#[derive(Default)]
pub struct Assembler {
    /// Last bits of MOD_SYNC, the newest in the lowest place.
    history: u32,
}

impl Assembler {
    /// Converts one block.
    ///
    /// Each word of `heard` holds 24 bits of sound, then the level of MOD_SYNC during this very
    /// frame, then one bit without meaning. Left is microphone A, right is microphone B.
    ///
    /// When `ready` is false the three channels are zero. An analyser that finds no reference
    /// refuses to measure, while a silent microphone alone would look like clean air.
    pub fn fill(&mut self, heard: &[[u32; 2]], ready: bool, frames: &mut [Frame]) {
        debug_assert_eq!(heard.len(), frames.len());
        for (words, frame) in heard.iter().zip(frames) {
            // The two words of a frame carry the same level: one is enough.
            self.history = self.history << 1 | (words[0] >> 1 & 1);
            if !ready {
                *frame = Frame::default();
                continue;
            }
            // The highest bit of the sound goes to the highest bit of the sample: the sign comes
            // with it, and the full scale does not depend on the number of bits.
            let [a, b] = words.map(|word| (word >> 2) << 8);
            let light = self.history >> CONVERTER_DELAY & 1 == 1;
            let reference = if light { REFERENCE } else { -REFERENCE };
            *frame = [a.to_le_bytes(), b.to_le_bytes(), reference.to_le_bytes()];
        }
    }
}

/// Chooses the size of each packet.
#[derive(Default)]
pub struct Pacer {
    /// Thousandths of a frame not sent yet.
    rest: u32,
}

impl Pacer {
    /// Number of frames of the next packet, with `waiting` frames ready to leave.
    ///
    /// Follows the nominal rate, 46 or 47 frames, and corrects by one frame when the reserve moves
    /// away: the two clocks differ by less than 0.05 %, while one frame is 2 %.
    pub fn next(&mut self, waiting: usize) -> usize {
        self.rest += SAMPLE_RATE;
        let nominal = (self.rest / 1_000) as usize;
        self.rest %= 1_000;
        let count = if waiting < LOW_FRAMES {
            nominal - 1
        } else if waiting > HIGH_FRAMES {
            nominal + 1
        } else {
            nominal
        };
        // An empty packet is allowed: it only says that there is nothing now.
        count.min(waiting)
    }
}

/// Class of an audio interface, and its two subclasses (USB Audio 1.0, appendix A).
pub const CLASS_AUDIO: u8 = 1;
/// Description of the device: what it can hear.
pub const SUBCLASS_CONTROL: u8 = 1;
/// The sound itself.
pub const SUBCLASS_STREAMING: u8 = 2;
/// Type of the descriptors that belong to an audio interface.
pub const CS_INTERFACE: u8 = 0x24;
/// Type of the descriptors that belong to an audio endpoint.
pub const CS_ENDPOINT: u8 = 0x25;

/// The microphones, as a source of three channels. No position (left, right...) is given: a
/// program that knows positions could mix the channels to make a stereo sound.
///
/// All the descriptors here are without their two first bytes, length and type, which the USB
/// library adds.
pub const INPUT_TERMINAL: [u8; 10] = [2, 1, 0x01, 0x02, 0, CHANNELS as u8, 0, 0, 0, 0];
/// The USB port, fed by the source number 1.
pub const OUTPUT_TERMINAL: [u8; 7] = [3, 2, 0x01, 0x01, 0, 1, 0];
/// The stream comes from the terminal number 2, has no declared delay, and is ordinary PCM.
pub const STREAM: [u8; 5] = [1, 2, 0, 1, 0];
/// Samples of 24 useful bits in 4 bytes, at one rate only: the clock of the modulation.
pub const FORMAT: [u8; 9] = [
    2,
    1,
    CHANNELS as u8,
    4,
    24,
    1,
    SAMPLE_RATE as u8,
    (SAMPLE_RATE >> 8) as u8,
    (SAMPLE_RATE >> 16) as u8,
];
/// The endpoint has no setting: neither its rate nor its pitch can be changed.
pub const ENDPOINT: [u8; 5] = [1, 0, 0, 0, 0];

/// First descriptor of the control interface. `streaming` is the number of the other interface.
pub const fn header(streaming: u8) -> [u8; 7] {
    // Total of this descriptor and of both terminals, each with its two first bytes.
    let total = (7 + INPUT_TERMINAL.len() + OUTPUT_TERMINAL.len() + 3 * 2) as u8;
    [1, 0x00, 0x01, total, 0, 1, streaming]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Word as the state machine gives it.
    fn word(sample: i32, sync: bool, noise: bool) -> u32 {
        (sample as u32 & 0xff_ffff) << 2 | u32::from(sync) << 1 | u32::from(noise)
    }

    /// The three numbers of a frame.
    fn numbers(frame: Frame) -> [i32; 3] {
        frame.map(i32::from_le_bytes)
    }

    /// Extreme values keep their sign, and the bit without meaning changes nothing.
    #[test]
    fn samples_are_placed_in_the_high_bits() {
        let (low, high) = (-(1 << 23), (1 << 23) - 1);
        for noise in [false, true] {
            let heard = [
                [word(low, false, noise), word(high, false, noise)],
                [word(-1, false, noise), word(1, false, noise)],
            ];
            let mut frames = [Frame::default(); 2];
            Assembler::default().fill(&heard, true, &mut frames);
            assert_eq!(numbers(frames[0])[..2], [i32::MIN, high << 8]);
            assert_eq!(numbers(frames[1])[..2], [-256, 256]);
        }
    }

    /// The edge of the reference must come exactly as late as the sound of the same instant, also
    /// when this delay crosses the border between two blocks.
    #[test]
    fn the_reference_waits_for_the_sound() {
        let heard: Vec<_> = (0..256)
            .map(|i| [word(0, i >= 120, true), word(0, i >= 120, false)])
            .collect();
        let mut assembler = Assembler::default();
        let mut frames = [Frame::default(); 256];
        for (heard, frames) in heard.chunks(128).zip(frames.chunks_mut(128)) {
            assembler.fill(heard, true, frames);
        }
        let rise = frames.iter().position(|frame| numbers(*frame)[2] > 0);
        assert_eq!(rise, Some(150));
        assert_eq!(numbers(frames[149])[2], -REFERENCE);
    }

    /// Sound without a reliable converter must not be measurable at all.
    #[test]
    fn nothing_leaves_before_the_converter_is_ready() {
        let mut assembler = Assembler::default();
        let mut frames = [[[1; 4]; CHANNELS]; 64];
        assembler.fill(&[[word(5, true, true); 2]; 64], false, &mut frames);
        assert!(frames.iter().all(|frame| numbers(*frame) == [0; 3]));
        // The history went on meanwhile: the reference is right from the first good frame.
        assembler.fill(&[[word(5, true, true); 2]], true, &mut frames[..1]);
        assert_eq!(numbers(frames[0]), [5 << 8, 5 << 8, REFERENCE]);
    }

    /// Ten minutes with clocks ten times worse than real crystals, and a computer that forgets to
    /// ask for ten milliseconds now and then. The reserve must never be empty nor full.
    #[test]
    fn the_reserve_stays_between_its_limits() {
        for ppm in [-500.0, 0.0, 500.0] {
            let mut pacer = Pacer::default();
            let (mut waiting, mut made, mut sent) = (2 * BLOCK_FRAMES, 0.0, 0);
            for ms in 0..600_000 {
                made += 46.875 * (1.0 + ppm / 1e6);
                if made >= BLOCK_FRAMES as f64 {
                    made -= BLOCK_FRAMES as f64;
                    waiting += BLOCK_FRAMES;
                }
                assert!(
                    waiting <= (BLOCKS - 1) * BLOCK_FRAMES,
                    "{ppm} ppm: too full at {ms} ms"
                );
                if ms % 5_000 < 4_990 {
                    let count = pacer.next(waiting);
                    assert!((45..=PACKET_FRAMES).contains(&count), "{count} at {ms} ms");
                    waiting -= count;
                    sent += count;
                }
            }
            assert!(sent > 0);
        }
    }

    /// Nothing to send is not an error.
    #[test]
    fn a_packet_never_has_more_than_what_waits() {
        let mut pacer = Pacer::default();
        assert_eq!([0, 10].map(|waiting| pacer.next(waiting)), [0, 10]);
    }

    /// The computer refuses the whole device when a length is wrong. The total is the one of the
    /// three descriptors with their lengths and types: 9 + 12 + 9.
    #[test]
    fn descriptors_have_the_lengths_of_the_standard() {
        assert_eq!(header(3), [1, 0, 1, 30, 0, 1, 3]);
        assert_eq!(FORMAT[6..], [0x1b, 0xb7, 0]);
        // A full speed device may not ask for more than 1023 bytes in a packet.
        assert_eq!(PACKET_BYTES, 576);
    }
}

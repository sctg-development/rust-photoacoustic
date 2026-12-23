// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Access to the DS2431 memory inside the laser key, on its single wire.
//!
//! The key is read once per second while everything is off, so the host soon sees that a laser is
//! present and which one. Changing the laser still needs a power cycle: unplugging it opens its
//! thermistor, and U11 keeps this fault until the 12 V is removed.

use embassy_rp::peripherals::{PIN_4, PIO1};
use embassy_rp::pio::{self, Pio};
use embassy_rp::pio_programs::onewire::{PioOneWire, PioOneWireProgram};
use embassy_rp::{Peri, bind_interrupts};
use embassy_time::Timer;
use laser_driver_core::key::{KEY_BYTES, KeyError, LaserKey};

bind_interrupts!(struct Irqs {
    PIO1_IRQ_0 => pio::InterruptHandler<PIO1>;
});

/// Commands of the memory. The first one speaks to the only chip of the wire without its number.
const SKIP_ROM: u8 = 0xcc;
const READ_MEMORY: u8 = 0xf0;
const WRITE_SCRATCHPAD: u8 = 0x0f;
const READ_SCRATCHPAD: u8 = 0xaa;
const COPY_SCRATCHPAD: u8 = 0x55;
/// The memory is written by rows of 8 bytes.
const ROW: usize = 8;

/// Memory of the laser key.
pub struct KeyMemory {
    /// The PIO makes the slots of a few microseconds, which interrupts would disturb if the
    /// processor made them.
    wire: PioOneWire<'static, PIO1, 0>,
}

impl KeyMemory {
    /// Opens the wire. R242 is its pull-up.
    pub fn new(pio: Peri<'static, PIO1>, pin: Peri<'static, PIN_4>) -> Self {
        let Pio {
            mut common, sm0, ..
        } = Pio::new(pio, Irqs);
        let program = PioOneWireProgram::new(&mut common);
        Self {
            wire: PioOneWire::new(&mut common, sm0, pin, &program),
        }
    }

    /// Sends the beginning of an exchange.
    async fn start(&mut self, bytes: &[u8]) {
        // The answer to the reset is not used: an absent memory reads as 0xff everywhere, and
        // the content is protected by its own checksum.
        self.wire.reset().await;
        self.wire.write_bytes(&[SKIP_ROM]).await;
        self.wire.write_bytes(bytes).await;
    }

    /// Reads and checks the key, in about 45 ms.
    ///
    /// # Errors
    /// See [`KeyError`].
    pub async fn read(&mut self) -> Result<LaserKey, KeyError> {
        let mut bytes = [0; KEY_BYTES];
        self.start(&[READ_MEMORY, 0, 0]).await;
        self.wire.read_bytes(&mut bytes).await;
        // The pull-up resistor gives ones when nobody answers.
        if bytes.iter().all(|byte| *byte == 0xff) {
            return Err(KeyError::Missing);
        }
        LaserKey::decode(&bytes)
    }

    /// Writes the key, in about 0.3 s. Returns true when the memory really contains it.
    pub async fn write(&mut self, key: &LaserKey) -> bool {
        // The last row is completed with zeros, which nobody reads.
        let mut image = [0; KEY_BYTES.next_multiple_of(ROW)];
        image[..KEY_BYTES].copy_from_slice(&key.encode());
        for (row, bytes) in image.as_chunks::<ROW>().0.iter().enumerate() {
            let address = (row * ROW) as u8;
            self.start(&[WRITE_SCRATCHPAD, address, 0]).await;
            self.wire.write_bytes(bytes).await;
            // The memory only copies the row if it is given back what it answers here.
            self.start(&[READ_SCRATCHPAD]).await;
            let mut echo = [0; 3 + ROW];
            self.wire.read_bytes(&mut echo).await;
            if echo[3..] != bytes[..] || echo[0] != address {
                return false;
            }
            self.start(&[COPY_SCRATCHPAD, echo[0], echo[1], echo[2]])
                .await;
            // 10 ms in the datasheet. The wire stays high meanwhile, which feeds the memory.
            Timer::after_millis(13).await;
        }
        // The echo above only proves the transfer. This reads the memory itself.
        self.read().await.as_ref() == Ok(key)
    }
}

// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Settings kept in the last block of the program memory.
//!
//! The chip has no other memory that survives a power cut. `memory.x` reserves this block, so a
//! new program can never be written over it, nor grow into it.
//!
//! While the block is erased (about 50 ms) the processor cannot read its own program: it stops,
//! interrupts included. This is only done when everything is off. The modulation may miss a
//! block meanwhile, which is without effect since it is silent.

use embassy_rp::Peri;
use embassy_rp::flash::{Blocking, ERASE_SIZE, Flash, PAGE_SIZE};
use embassy_rp::peripherals::FLASH;
use laser_driver_core::settings::{CellSensors, SETTINGS_BYTES};

/// Size of the W25Q16.
const FLASH_BYTES: usize = 2 * 1024 * 1024;
/// Position of the last block; the same value is in `memory.x`.
const BLOCK: u32 = (FLASH_BYTES - ERASE_SIZE) as u32;

/// Program memory, seen as the place of the settings.
pub struct Settings {
    flash: Flash<'static, FLASH, Blocking, FLASH_BYTES>,
}

impl Settings {
    /// Takes the memory.
    pub fn new(flash: Peri<'static, FLASH>) -> Self {
        Self {
            flash: Flash::new_blocking(flash),
        }
    }

    /// Unique number of the memory chip, used as the serial number of the board.
    ///
    /// Zero if it cannot be read. Two boards on one computer then look the same, which is not
    /// worth a stop.
    pub fn board_id(&mut self) -> [u8; 8] {
        let mut id = [0; 8];
        match self.flash.blocking_unique_id(&mut id) {
            Ok(()) => id,
            Err(_) => [0; 8],
        }
    }

    /// Reads the thermistors of the cell; `None` when they were never configured.
    pub fn load(&mut self) -> Option<CellSensors> {
        let mut bytes = [0; SETTINGS_BYTES];
        self.flash.blocking_read(BLOCK, &mut bytes).ok()?;
        CellSensors::decode(&bytes)
    }

    /// Stores the thermistors of the cell. Returns true when the memory really contains them.
    pub fn store(&mut self, sensors: &CellSensors) -> bool {
        // The chip only writes whole pages; the rest stays as after the erasing.
        let mut page = [0xff; PAGE_SIZE];
        page[..SETTINGS_BYTES].copy_from_slice(&sensors.encode());
        let end = BLOCK + ERASE_SIZE as u32;
        let written = self
            .flash
            .blocking_erase(BLOCK, end)
            .and_then(|()| self.flash.blocking_write(BLOCK, &page));
        written.is_ok() && self.load().as_ref() == Some(sensors)
    }
}

// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Logic of the digital laser / TEC driver, free of any hardware access.
//!
//! | Module | Role |
//! |---|---|
//! | [`scale`] | converter codes <-> physical units, from the resistors of the schematic |
//! | [`thermistor`] | resistance ratio <-> temperature |
//! | [`key`] | content of the memory inside the laser key |
//! | [`controller`] | state machine that switches the laser and its TEC on and off |
//! | [`cell`] | temperature regulation of the gas cell |
//! | [`settings`] | thermistors of the gas cell, kept by the board |
//! | [`synth`] | sine wave that modulates the laser, and its synchronisation signal |
//! | [`microphones`] | settings of the converter of the microphones |
//! | [`sound`] | three channels of the USB sound card, and the size of its packets |
//! | [`protocol`] | messages exchanged with the host |
//! | [`link`] | framing of these messages on a serial line |
//!
//! Units: the whole crate uses integers with the unit in the name (`_ua` microamperes, `_mv`
//! millivolts, `_mk` thousandths of a degree Celsius, `_ms` milliseconds). A bare number has
//! already burnt lasers in other projects: 10 A was once assumed where the board gives 1 A.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod cell;
pub mod controller;
pub mod key;
pub mod link;
pub mod microphones;
pub mod protocol;
pub mod scale;
pub mod settings;
pub mod sound;
pub mod synth;
pub mod thermistor;

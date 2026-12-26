// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Messages between the host (USB client or analyser) and the board.
//!
//! The host asks, the board answers, one message at a time. The board never talks first: a host
//! that opens the port in the middle of a session has nothing to throw away.
//!
//! The order of the variants and of the fields IS the binary format (postcard writes no names).
//! Add new variants at the end, never move one, and raise [`VERSION`] for any other change.

use crate::key::{KeyError, LaserKey};
use crate::settings::CellSensors;
use serde::{Deserialize, Serialize};

/// Version of this format, given by [`Response::Info`].
pub const VERSION: u8 = 1;

/// Question or order of the host.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Request {
    /// Who are you? The only message whose format can never change.
    Info,
    /// Measurements and states. To be sent regularly: silence switches the laser off.
    Status,
    /// Content of the laser key.
    Key,
    /// Writes the laser key. Only when everything is off, for the workshop.
    WriteKey(LaserKey),
    /// Starts the TEC or moves it to another temperature.
    TecOn {
        /// Temperature of the laser.
        target_mk: i32,
    },
    /// Stops the TEC; the laser must be off.
    TecOff,
    /// Starts the laser or changes its mean current.
    LaserOn {
        /// Mean current.
        mean_ua: u32,
    },
    /// Stops the laser.
    LaserOff,
    /// Sine wave added to the mean current.
    Modulation {
        /// Frequency in thousandths of a hertz, 0.1 to 20 000 Hz.
        millihertz: u32,
        /// Peak current: half of the peak-to-peak value, 30 % of the mean current at most. Zero stops
        /// the modulation.
        peak_ua: u32,
        /// Moves the edges of the synchronisation signal, in thousandths of a turn.
        sync_shift: u16,
    },
    /// Regulates the gas cell; `None` stops it.
    Cell {
        /// Temperature of the cell.
        target_mk: Option<i32>,
    },
    /// Forgets the last fault.
    ClearFault,
    /// Longest silence of the host while the laser is on.
    Lease {
        /// 500 to 60 000 ms.
        ms: u32,
    },
    /// Restarts as a USB disk that accepts a new program. Only when everything is off.
    Bootloader,
    /// Which thermistors are configured for the gas cell?
    CellSensors,
    /// Configures the thermistors of the gas cell, for good. Only when everything is off.
    SetCellSensors(CellSensors),
    /// State of the microphones and of their stream.
    Microphones,
    /// Changes the gains of the microphones, at any moment. The three channels of the sound card
    /// are silent for one or two seconds meanwhile, so that no measurement mixes two gains.
    ///
    /// The amplitude of the sound follows the gain, and so does the calibration of the analyser.
    /// The board forgets the gains when it restarts: send them again before a measurement.
    SetMicrophones {
        /// Gains of the microphones A and B in half decibels, -24 to 64 (-12 to +32 dB).
        gains_half_db: [i8; 2],
    },
}

/// Answer of the board.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Response {
    /// Answer to [`Request::Info`].
    Info {
        /// Version of the messages, see [`VERSION`].
        protocol: u8,
        /// Version of the program.
        firmware: [u8; 3],
        /// First digits of the git commit of the program.
        commit: u32,
        /// True when the watchdog caused the last restart: the program had stopped or failed,
        /// or it has just been installed through USB, which also ends with the watchdog.
        watchdog_reset: bool,
    },
    /// Answer to [`Request::Status`].
    Status(Status),
    /// Answer to [`Request::Key`].
    Key(Result<LaserKey, KeyError>),
    /// The order is accepted. Its effect is visible in the next states.
    Done,
    /// The order is refused and nothing changed.
    Refused(Refusal),
    /// Answer to [`Request::CellSensors`]; `None` when they were never configured.
    CellSensors(Option<CellSensors>),
    /// Answer to [`Request::Microphones`].
    Microphones(Microphones),
}

/// Microphones of the gas cell, heard through the sound card of the USB port.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Microphones {
    /// Converter.
    pub state: MicrophoneState,
    /// Gains asked, see [`Request::SetMicrophones`].
    pub gains_half_db: [i8; 2],
    /// True while a program of the computer records.
    pub listening: bool,
    /// Blocks of 128 frames lost since the start because the computer was too slow. A growing
    /// number means holes in the sound.
    pub lost_blocks: u32,
}

/// Converter of the microphones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MicrophoneState {
    /// It does not answer. The laser works all the same.
    #[default]
    Missing,
    /// It answers, but its settings or its clocks are not ready.
    Starting,
    /// The sound is valid.
    Running,
}

/// Measurements and states of the board.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// Time since the start of the program.
    pub uptime_ms: u32,
    /// Regulation of the laser temperature.
    pub tec: TecState,
    /// Laser.
    pub laser: LaserState,
    /// Reason of the last automatic stop.
    pub fault: Option<Fault>,
    /// Laser temperature.
    pub laser_mk: Option<i32>,
    /// Mean current asked to the DAC.
    pub set_ua: u32,
    /// Mean current measured.
    pub current_ua: u32,
    /// Voltage between the two wires of the laser.
    pub laser_mv: u32,
    /// Magnitude of the TEC current.
    pub tec_ua: u32,
    /// True while the TEC heats the laser.
    pub tec_heats: bool,
    /// Supply of the laser, chosen by SW1.
    pub laser_supply_mv: u32,
    /// 12 V input.
    pub input_mv: u32,
    /// 5 V rail.
    pub logic_mv: u32,
    /// Temperature of the gas cell.
    pub cell_mk: Option<i32>,
    /// Temperature of the hot side of the Peltier of the cell.
    pub sink_mk: Option<i32>,
    /// Power of the cell in thousandths, negative when it cools.
    pub cell_drive: i16,
    /// Reason why the regulation of the cell stopped.
    pub cell_fault: Option<CellFault>,
}

/// Regulation of the laser temperature.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TecState {
    /// No power on the bridge.
    #[default]
    Off,
    /// Looks for the present temperature.
    Searching,
    /// The set-point moves slowly to the target.
    Moving,
    /// The set-point is reached, the temperature is not stable yet.
    Settling,
    /// Stable: the laser may start.
    Ready,
}

/// Laser.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaserState {
    /// Relays open.
    #[default]
    Off,
    /// Relays closing, no current.
    Closing,
    /// Low current, to compare the measurement with the request.
    Testing,
    /// Normal operation, ramps included.
    On,
    /// Current stopped, relays still closed for a few milliseconds.
    Opening,
}

/// Reason of an automatic stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fault {
    /// The laser key was removed or changed.
    KeyLost,
    /// Thermistor of the laser cut, shorted or never found. The controller of the TEC keeps
    /// this fault until the 12 V is removed: plug the laser BEFORE switching the board on.
    Thermistor,
    /// The hardware protection cut the laser: current above the resistor of the key.
    HardwareTrip,
    /// The 12 V input is too low or too high.
    InputSupply,
    /// The laser supply does not suit this laser: check SW1.
    LaserSupply,
    /// The laser is outside its limits, or its temperature never became stable.
    Temperature,
    /// The measured current is not the requested one: check JP2, JP4 and the cable. When it is only
    /// a few per cent away, look for a wrong resistor or a load on the output of the DAC U5.
    Current,
    /// The host has been silent for too long.
    LinkLost,
    /// The measuring converters do not answer: nothing can be checked any more.
    Converters,
}

/// Reason why the regulation of the cell stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CellFault {
    /// Thermistor of the cell cut or shorted.
    CellSensor,
    /// Thermistor of the hot side cut or shorted.
    SinkSensor,
    /// The cell is too hot.
    CellTooHot,
    /// The hot side of the Peltier is too hot: check the fan.
    SinkTooHot,
}

/// Reason to refuse an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    /// The laser key cannot be used.
    Key(KeyError),
    /// Above a limit of the key or of the board.
    OutOfRange,
    /// The temperature is not stable yet, or the laser is still stopping.
    NotReady,
    /// The laser must be off first.
    LaserOn,
    /// Everything must be off first.
    Busy,
    /// A fault must be cleared first.
    Faulted,
    /// The memory did not keep what was written.
    WriteFailed,
    /// The thermistors of the gas cell are not configured, see [`Request::SetCellSensors`].
    CellSensorsUnknown,
}

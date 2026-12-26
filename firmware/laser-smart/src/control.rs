// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Main loop: measure, decide, act, about 75 times per second.
//!
//! To add an order: a variant at the end of `Request` in the protocol, its rule in the controller
//! with its tests, and one line in `Control::answer`. A rule written here would escape the tests,
//! because this crate only runs on the board.
//!
//! Three independent mechanisms stop the laser when this loop fails:
//!
//! | Failure | Mechanism | Delay |
//! |---|---|---|
//! | the program panics or leaves its memory | restart of the chip | microseconds |
//! | the loop or the cell task is stuck | watchdog | 1 s |
//! | the current is too high, whatever the program does | latch of the board | microseconds |
//!
//! The colour of the light says little to a person in front of the analyser, hence the three rhythms
//! of the green LED: slow when the program lives, steady when the laser is on, fast after a fault.
//! The host has the details in the answer to `Status`.
//!
//! The order of the lines in the loop is a safety matter. The orders come first, because they only
//! change wishes. The decision follows the measurements without any wait in between. The watchdog
//! comes last, so that it is only fed by a loop that has really reached its end.
//!
//! The status is prepared at the end of a loop and sent during the next one: it is at most one
//! round old. It is always complete, even when nothing is powered, so that a host can check the
//! supplies before the first start.
//!
//! The key is only read while everything is off. During a measurement the program relies on the
//! hardware instead: the link of the key holds the relays, so removing it opens them at once,
//! whatever this loop is doing.

use core::sync::atomic::Ordering;

use embassy_rp::gpio::Output;
use embassy_rp::rom_data::reset_to_usb_boot;
use embassy_rp::watchdog::Watchdog;
use embassy_time::{Duration, Instant, Timer};
use laser_smart_core::cell::Cell;
use laser_smart_core::controller::Controller;
use laser_smart_core::microphones;
use laser_smart_core::protocol::{
    self, LaserState, MicrophoneState, Microphones, Refusal, Request, Response, Status,
};
use laser_smart_core::scale::{self, Range, Voltage};
use laser_smart_core::settings::CellSensors;
use laser_smart_core::synth::Synth;

use crate::audio::{self, Wave};
use crate::board::{Board, Measures};
use crate::key_memory::KeyMemory;
use crate::settings::Settings;
use crate::{cell, links, sound};

/// Longest life without a complete loop. The longest steps are the writing of a key, 0.3 s, and the
/// erasing of the settings, 0.4 s at worst.
const WATCHDOG: Duration = Duration::from_millis(1_000);
/// Period of the reading of the key while everything is off.
const KEY_PERIOD_MS: u32 = 1_000;
/// Period of the check of the converter of the microphones.
const MICROPHONES_PERIOD_MS: u32 = 1_000;
/// Longest silence of the cell task: ten of its periods.
const CELL_SILENCE_MS: u32 = 1_000;

/// Version of this program, from Cargo.toml.
const FIRMWARE: [u8; 3] = [
    number(env!("CARGO_PKG_VERSION_MAJOR"), 10) as u8,
    number(env!("CARGO_PKG_VERSION_MINOR"), 10) as u8,
    number(env!("CARGO_PKG_VERSION_PATCH"), 10) as u8,
];
/// Commit of this program, from build.rs.
const COMMIT: u32 = number(env!("LASER_SMART_COMMIT"), 16);

/// Reads a number at compile time; a text that is not one stops the build.
const fn number(text: &str, radix: u32) -> u32 {
    match u32::from_str_radix(text, radix) {
        Ok(value) => value,
        Err(_) => panic!("not a number"),
    }
}

/// Milliseconds since the start. They wrap after 49 days; every user only takes differences.
fn now() -> u32 {
    Instant::now().as_millis() as u32
}

/// Everything that the orders of the host can change.
struct Control {
    /// Decides everything about the laser and its TEC.
    controller: Controller,
    /// Memory of the laser key.
    key: KeyMemory,
    /// Memory of the board itself: the thermistors of the cell.
    settings: Settings,
    /// Frequency and phase asked by the host; the amplitude comes from the controller.
    wave: Wave,
    /// Answer to the next `Status`, always ready: a question never waits for a measurement.
    status: Status,
    /// Told to the host, which can keep a trace of it: a restart alone in the night has a cause.
    after_watchdog: bool,
    /// Restart asked by the host, done at the end of the loop once the answer is prepared.
    bootloader: bool,
    /// Gains asked for the microphones, and state of their converter.
    gains_half_db: [i8; 2],
    microphones: MicrophoneState,
    /// The host has changed a gain: check the converter now instead of at the next second.
    new_gains: bool,
    /// Laser current averaged on 16 rounds, times 16: the modulation makes one round move.
    current: i32,
}

/// Runs the laser and its TEC for ever.
///
/// The five steps always come in the same order: orders, key, measurements, decision, outputs. The
/// outputs therefore never depend on a measurement older than one loop.
#[embassy_executor::task]
pub async fn run(
    mut board: Board,
    key: KeyMemory,
    settings: Settings,
    mut led: Output<'static>,
    mut watchdog: Watchdog,
    after_watchdog: bool,
) {
    let mut control = Control {
        controller: Controller::new(),
        key,
        settings,
        wave: Wave {
            millihertz: 1_000_000,
            sync_shift: 0,
            amplitude: 0,
        },
        status: Status::default(),
        after_watchdog,
        bootloader: false,
        gains_half_db: microphones::START_GAINS_HALF_DB,
        microphones: MicrophoneState::Missing,
        new_gains: true,
        current: 0,
    };
    // In the past, so that the key is read in the first loop.
    let mut key_read = now().wrapping_sub(KEY_PERIOD_MS);
    let mut microphones_checked = now();
    // Last number of steps of the cell task, and when it changed.
    let mut cell_seen = (0, now());
    // Otherwise a breakpoint would restart the chip. The outputs then stay as they are: never stop
    // the program with a debugger while a real laser is on.
    watchdog.pause_on_debug(true);
    watchdog.start(WATCHDOG);
    loop {
        // At most two orders wait here, one per link, so this loop is short.
        while let Ok((port, request)) = links::REQUESTS.try_receive() {
            // Any valid message proves that the host is alive, even a refused one.
            control.controller.host_is_alive(now());
            let answer = control.answer(request).await;
            links::ANSWERS[port].signal(answer);
        }
        // Only while everything is off: the wire of the key runs beside the thermistor.
        if control.controller.idle() && now().wrapping_sub(key_read) >= KEY_PERIOD_MS {
            key_read = now();
            let key = control.key.read().await;
            control.controller.set_key(key);
        }

        // This wait gives their time to the other tasks. It also sets the speed of the loop.
        let measures = board.measure().await;
        let outputs = match &measures {
            Some(measures) => control.controller.step(&measures.inputs, now()),
            None => {
                // The converters may be missing for good: do not take the whole processor.
                Timer::after_millis(5).await;
                control.controller.step_blind()
            }
        };
        // At once after the decision: nothing may delay a stop.
        board.apply(&outputs);
        // The amplitude always follows the state machine, so the modulation cannot remain after a
        // stop.
        control.wave.amplitude = outputs.modulation_q31;
        audio::set(control.wave);
        control.refresh(measures.as_ref());
        // After the outputs: this exchange lasts 2 ms, and the next measurement waits for it.
        if control.new_gains || now().wrapping_sub(microphones_checked) >= MICROPHONES_PERIOD_MS {
            microphones_checked = now();
            control.new_gains = false;
            control.microphones = board.microphones(control.gains_half_db).await;
            audio::set_hearing(control.microphones == MicrophoneState::Running);
        }

        // Steady: laser on. Slow: alive. Fast: a fault waits to be cleared.
        let (_, laser, fault) = control.controller.state();
        // Computed from the clock: it needs no timer and no other task.
        let blink = if fault.is_some() { 128 } else { 1_024 };
        led.set_level((laser == LaserState::On || now() & blink != 0).into());

        if control.bootloader {
            // Lets the answer leave. The controller is idle, and the restart frees every pin.
            Timer::after_millis(100).await;
            reset_to_usb_boot(0, 0);
        }
        // The two tasks share one processor but not their waits: the cell may be stuck on its
        // converter while this loop runs well.
        let steps = cell::STEPS.load(Ordering::Relaxed);
        if steps != cell_seen.0 {
            cell_seen = (steps, now());
        }
        // A stopped cell task could leave the heating on: only a restart switches it off.
        if now().wrapping_sub(cell_seen.1) < CELL_SILENCE_MS {
            watchdog.feed(WATCHDOG);
        }
    }
}

impl Control {
    /// Does what the host asks and prepares the answer.
    ///
    /// The rules are in the controller: this function only translates. An order that is refused has
    /// changed nothing.
    async fn answer(&mut self, request: Request) -> Response {
        let done = match request {
            Request::Info => {
                // Works without a key and after any fault: it is the first message of every host.
                return Response::Info {
                    protocol: protocol::VERSION,
                    firmware: FIRMWARE,
                    commit: COMMIT,
                    watchdog_reset: self.after_watchdog,
                };
            }
            // Also proves to the board that the host is alive: this is the message to repeat.
            Request::Status => return Response::Status(self.status),
            Request::Key => return Response::Key(self.controller.key()),
            Request::WriteKey(key) => self.write_key(&key).await,
            Request::TecOn { target_mk } => self.controller.tec_on(target_mk, now()),
            Request::TecOff => self.controller.tec_off(),
            Request::LaserOn { mean_ua } => self.controller.laser_on(mean_ua, now()),
            // Never refused, whatever the state is: a person who asks for darkness must get it.
            Request::LaserOff => {
                self.controller.laser_off(now());
                Ok(())
            }
            Request::Modulation {
                millihertz,
                peak_ua,
                sync_shift,
            } => self.modulation(millihertz, peak_ua, sync_shift),
            Request::Cell { target_mk } => {
                cell::with(|cell| cell.set_target(target_mk)).unwrap_or(Err(Refusal::NotReady))
            }
            Request::ClearFault => {
                self.controller.clear_fault();
                Ok(())
            }
            Request::Lease { ms } => self.controller.set_lease(ms),
            Request::Bootloader => {
                self.bootloader = self.everything_is_off();
                if self.bootloader {
                    Ok(())
                } else {
                    Err(Refusal::Busy)
                }
            }
            // `None` also during the first moments, before the cell task has started: the host asks
            // again if it does not believe it.
            Request::CellSensors => {
                return Response::CellSensors(cell::with(|cell| cell.sensors()).flatten());
            }
            Request::SetCellSensors(sensors) => self.set_cell_sensors(&sensors),
            Request::Microphones => {
                return Response::Microphones(Microphones {
                    state: self.microphones,
                    gains_half_db: self.gains_half_db,
                    listening: sound::listening(),
                    lost_blocks: sound::lost_blocks(),
                });
            }
            Request::SetMicrophones { gains_half_db } => self.set_microphones(gains_half_db),
        };
        match done {
            Ok(()) => Response::Done,
            Err(refusal) => Response::Refused(refusal),
        }
    }

    /// The restart to install a program leaves every pin floating for a long time: the cell must be
    /// off too, although the resistors of the board would stop it.
    fn everything_is_off(&self) -> bool {
        // A cell at its set-point needs no power for a moment, and a cell just stopped still has
        // some until its next step: both questions are necessary.
        let cell_off = |cell: &mut Cell| !cell.active() && cell.state().0 == 0;
        self.controller.idle() && cell::with(cell_off).unwrap_or(true)
    }

    /// Stores the thermistors of the cell and uses them at once. Only with everything off, because
    /// the processor stops while its program memory is written.
    fn set_cell_sensors(&mut self, sensors: &CellSensors) -> Result<(), Refusal> {
        if !self.everything_is_off() {
            return Err(Refusal::Busy);
        }
        // Checked before the erasing, so that a wrong order leaves the good settings in place.
        sensors.check()?;
        let written = self.settings.store(sensors);
        // After a failure the memory decides, as it will at the next start.
        let kept = self.settings.load();
        cell::with(|cell| cell.set_sensors(kept));
        if written {
            Ok(())
        } else {
            Err(Refusal::WriteFailed)
        }
    }

    /// Allowed while the laser is on: a gain changes nothing to the light.
    fn set_microphones(&mut self, gains_half_db: [i8; 2]) -> Result<(), Refusal> {
        microphones::check_gains(gains_half_db)?;
        if gains_half_db != self.gains_half_db {
            // Silent at once, before the converter starts to move towards the new gain. The host
            // sees the same thing in the answers.
            audio::set_hearing(false);
            self.microphones = MicrophoneState::Starting;
            self.gains_half_db = gains_half_db;
            self.new_gains = true;
        }
        Ok(())
    }

    /// Only with everything off, and only with limits that this program would accept afterwards: a
    /// key that nobody can read any more would have to be written on another board.
    async fn write_key(&mut self, key: &laser_smart_core::key::LaserKey) -> Result<(), Refusal> {
        if !self.controller.idle() {
            return Err(Refusal::Busy);
        }
        key.check().map_err(Refusal::Key)?;
        // Up to here nothing has changed. From here on the old content is lost.
        let written = self.key.write(key).await;
        // What is in the memory now, right or wrong, is what must be used.
        self.controller.set_key(self.key.read().await);
        if written {
            Ok(())
        } else {
            Err(Refusal::WriteFailed)
        }
    }

    /// The controller knows the limits of the current, the generator those of the frequency: both
    /// must agree before anything changes.
    fn modulation(
        &mut self,
        millihertz: u32,
        peak_ua: u32,
        sync_shift: u16,
    ) -> Result<(), Refusal> {
        // A stop is always accepted, whatever the frequency is.
        if peak_ua > 0 && !Synth::accepts(millihertz) {
            return Err(Refusal::OutOfRange);
        }
        // A frequency of zero is allowed with a zero current: a host that stops needs no valid
        // value.
        self.controller.set_modulation(peak_ua, millihertz)?;
        if peak_ua > 0 {
            (self.wave.millihertz, self.wave.sync_shift) = (millihertz, sync_shift);
        }
        Ok(())
    }

    /// Prepares the next answer to `Status`.
    fn refresh(&mut self, measures: Option<&Measures>) {
        // Field by field: a value that cannot be measured now keeps its last content.
        let status = &mut self.status;
        status.uptime_ms = now();
        (status.tec, status.laser, status.fault) = self.controller.state();
        status.laser_mk = self.controller.temperature_mk();
        status.set_ua = self.controller.mean_ua();
        if let Some(state) = cell::with(|cell| (cell.temperatures_mk(), cell.state())) {
            (
                (status.cell_mk, status.sink_mk),
                (status.cell_drive, status.cell_fault),
            ) = state;
        }
        // Without converters the last values stay; the fault tells that they are old.
        // All the values below come from the same round, so they can be compared with each other.
        let Some(Measures {
            inputs,
            logic,
            tec_heats,
        }) = measures
        else {
            return;
        };
        // Simple low-pass filter, about 0.2 s: enough for a stable display. The protection uses
        // the raw value, see `Controller::step`.
        self.current += i32::from(inputs.laser_current) - self.current / 16;
        // Without a key the range is unknown, but the relays are open and the current is zero.
        let range = self.controller.key().map_or(Range::High, |key| key.range);
        status.current_ua = scale::laser_current_ua(range, (self.current / 16) as i16);
        // Neither wire is at ground: only their difference is the voltage of the laser.
        let [plus, minus] = inputs
            .laser_wires
            .map(|code| scale::voltage_mv(Voltage::LaserWire, code));
        status.laser_mv = plus.saturating_sub(minus);
        status.tec_ua = scale::tec_current_ua(inputs.tec_current);
        status.tec_heats = *tec_heats;
        status.laser_supply_mv = scale::voltage_mv(Voltage::Supply, inputs.laser_supply);
        status.input_mv = scale::voltage_mv(Voltage::Supply, inputs.supply_12v);
        status.logic_mv = scale::voltage_mv(Voltage::Logic, *logic);
    }
}

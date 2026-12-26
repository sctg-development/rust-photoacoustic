// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! State machine of the laser and of its TEC.
//!
//! Pure function of the measurements and of the time: [`Controller::step`] receives what the
//! converters read and returns the state that every output must have. It never waits, so that
//! the reaction to a fault is one period (about 10 ms) whatever the current operation is.
//!
//! This program is the second line of defence. The first one is on the board and works without
//! it: the resistor of the laser key limits the current in a microsecond, and a latch opens the
//! relays. Nothing here may make this protection harder to trigger.
//!
//! ```text
//! TEC:    Off -> Searching -> Moving -> Settling -> Ready
//! laser:  Off -> Closing -> Testing -> On -> Opening -> Off
//! ```
//!
//! The laser only starts when the TEC is `Ready`, and any fault goes straight to `Off`.
//!
//! Choice of the reaction to a fault:
//!
//! | Fault | Laser | TEC | Reason |
//! |---|---|---|---|
//! | current, laser supply, latch, silent host | off | stays | a stable temperature is safer |
//! | thermistor, temperature | off | off | the regulation itself may be wrong |
//! | 12 V input, converters, key | off | off | nothing can be trusted any more |
//!
//! Rules to keep when this file changes:
//!
//! 1. an order is checked completely before it changes anything;
//! 2. a fault stays until the host clears it, and clearing it starts nothing;
//! 3. each phase has a longest duration, so that nothing can wait for ever;
//! 4. dates are only compared through `wrapping_sub`, because the clock wraps after 49 days.
//!
//! How to follow a start in the code: the host sends `TecOn`, which only stores the target. The
//! steps then find the present temperature (`Searching`), walk to the target (`Moving`) and wait
//! (`Settling`). `LaserOn` is accepted in `Ready` only. The relays close without current
//! (`Closing`), a small current is compared with its measurement (`Testing`), and the ramp goes to
//! the requested value (`On`). Each arrow of the drawing is one arm of a `match` in `step_tec` or
//! `step_laser`.
//!
//! The phases of the TEC exist because the set-point DAC starts at zero: without them the loop
//! would push at full power towards an impossible temperature at each start.
//!
//! The host may change the temperature or the current at any time: the ramps start again from the
//! present value, so there is no jump and no need to stop.

use crate::key::{KeyError, LaserKey};
use crate::protocol::{Fault, LaserState, Refusal, TecState};
use crate::scale::{self, Range, Voltage};

/// What the board measures, read again before each step.
#[derive(Clone, Copy, Debug)]
pub struct Inputs {
    /// Code of I_READ_LAS.
    pub laser_current: i16,
    /// Code of DELTA_T.
    pub delta_t: i16,
    /// Code of I_READ_TEC.
    pub tec_current: i16,
    /// Code of the 12 V input.
    pub supply_12v: i16,
    /// Codes of both wires of the laser.
    pub laser_wires: [i16; 2],
    /// Code of the laser supply, before the relays.
    pub laser_supply: i16,
    /// Level of FAULT_TEC: high when the thermistor is inside the window of U11.
    pub thermistor_ok: bool,
    /// Level of LAS_ARMED: high while the hardware protection has not tripped.
    pub armed: bool,
}

/// State wanted for every output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outputs {
    /// ON/OFF_TEC: relay of the TEC supply, which also feeds the relays of the laser.
    pub tec_on: bool,
    /// ON/OFF_LAS: relays of the laser. Its low level also clears the DAC and the latch.
    pub laser_relays: bool,
    /// LASER_OFF: closes the transistor of the current source.
    pub laser_inhibit: bool,
    /// Code of the TEC DAC. To be written again after each rise of `tec_on`, which clears it.
    pub tec_code: u16,
    /// Code of the laser DAC. To be written again after each rise of `laser_relays`.
    pub laser_code: u16,
    /// Amplitude of the modulation, Q31 of the full scale of the audio DAC.
    pub modulation_q31: i32,
}

impl Outputs {
    /// Everything off: the state of the board while the processor is in reset.
    pub const SAFE: Self = Self {
        tec_on: false,
        laser_relays: false,
        laser_inhibit: true,
        tec_code: 0,
        laser_code: 0,
        modulation_q31: 0,
    };
}

/// Limits of the 12 V input. Above 13.2 V the gate drivers of the TEC are destroyed.
const INPUT_MV: core::ops::RangeInclusive<u32> = 10_500..=13_200;
/// Consecutive bad readings before an analog fault: one alone may be an electric disturbance.
const BAD_READINGS: u8 = 3;
/// The regulation is good inside this error, for this time.
const READY_ERROR_MK: i32 = 50;
/// Three seconds without leaving the window: a simple crossing during an oscillation is not
/// stability.
const READY_TIME_MS: u32 = 3_000;
/// Error above which the TEC is no longer called ready.
const LOST_ERROR_MK: i32 = 200;
/// Longest time to settle. Beyond, the TEC heats its own heat sink and will never succeed.
const SETTLE_LIMIT_MS: u32 = 120_000;
/// Longest time to find the present temperature after the start.
const SEARCH_LIMIT_MS: u32 = 3_000;
/// Slope of the temperature: a laser on its ceramic does not like thermal shocks.
const TEC_MK_PER_S: u32 = 1_000;
/// Slope of the laser current.
const LASER_UA_PER_MS: u32 = 100;
/// Time for the relays (0.3 ms) and the latch. Much longer than three periods, so that a wrong
/// laser supply is always found before the first current.
const CLOSING_MS: u32 = 100;
/// Length of the test at low current, and delay before the read-back is trusted.
const TEST_MS: u32 = 100;
/// Steady current before the modulation starts: the read-back settles, then three good readings.
/// A sine wave hides an error of a few per cent, so this is the moment when the mean is verified.
const CHECK_MS: u32 = 150;
/// The relays open after the current has stopped, so that they never cut an inductive wire.
const OPENING_MS: u32 = 20;
/// Deepest modulation, in per cent of the mean current.
///
/// Two reasons. The wavelength follows the current: beyond some 10 % the laser leaves the gas line for
/// most of the period, and the signal falls. And the harmonics grow with the depth, while a detection at
/// twice the frequency reads the second one as gas. See `hardware/laser-smart/doc/modulation.md`.
pub const MAX_DEPTH_PERCENT: u32 = 30;
/// Shortest time during which the converter averages the current, in seconds.
///
/// U331 converts at 475 samples per second, 10 % faster at most: 1.9 ms. A little less is used here, for
/// the response of the current source, which gives up to 4 % more modulation than asked at 2 kHz.
const AVERAGING_S: f32 = 1.8e-3;
/// Accepted values of the silence of the host.
const LEASE_MS: core::ops::RangeInclusive<u32> = 500..=60_000;

/// State of the laser and of its TEC.
pub struct Controller {
    /// Limits of the laser that is plugged in, or the reason why they are unknown.
    key: Result<LaserKey, KeyError>,
    /// Phase of each half of the board.
    tec: TecState,
    laser: LaserState,
    /// First fault since the last [`Controller::clear_fault`]. It blocks every start.
    fault: Option<Fault>,
    /// Temperature asked by the host, and the one given to the DAC now.
    target_mk: i32,
    set_mk: i32,
    /// Start of the present TEC phase, and of the good period in it.
    tec_since: u32,
    good_since: u32,
    laser_since: u32,
    /// Last change of the mean current. The current is compared closely once it no longer moves.
    steady_since: u32,
    /// Mean current asked by the host, and the one given to the DAC now, during a ramp.
    mean_target_ua: u32,
    mean_ua: u32,
    /// Peak modulation asked by the host. It stays when the laser stops.
    modulation_ua: u32,
    /// Its frequency in thousandths of a hertz: it tells how much of it the read-back still shows.
    modulation_mhz: u32,
    temperature_mk: Option<i32>,
    /// Accepted silence of the host, and date of its last message.
    lease_ms: u32,
    last_word: u32,
    /// Date of the last step: the ramps depend on the time, not on the speed of the loop.
    last_step: u32,
    /// Bad readings in a row: input, laser supply, temperature, current, converters.
    bad: [u8; 5],
    /// Last decision. The next measurements must be compared with it, not with a newer one.
    outputs: Outputs,
}

impl Default for Controller {
    fn default() -> Self {
        Self::new()
    }
}

impl Controller {
    /// Everything off and no key read yet.
    pub fn new() -> Self {
        Self {
            key: Err(KeyError::Missing),
            tec: TecState::Off,
            laser: LaserState::Off,
            fault: None,
            target_mk: 25_000,
            set_mk: 25_000,
            tec_since: 0,
            good_since: 0,
            laser_since: 0,
            steady_since: 0,
            mean_target_ua: 0,
            mean_ua: 0,
            modulation_ua: 0,
            modulation_mhz: 0,
            temperature_mk: None,
            lease_ms: 5_000,
            last_word: 0,
            last_step: 0,
            bad: [0; 5],
            outputs: Outputs::SAFE,
        }
    }

    /// Gives the result of the last reading of the key. Losing the key stops everything.
    pub fn set_key(&mut self, key: Result<LaserKey, KeyError>) {
        // Another key means another laser: its limits must not be mixed with a running one.
        // Reading the same key again is the normal case, and must change nothing.
        if self.key != key && (self.tec != TecState::Off || self.laser != LaserState::Off) {
            self.trip(Fault::KeyLost);
        }
        self.key = key;
    }

    /// Key in use.
    pub fn key(&self) -> Result<LaserKey, KeyError> {
        self.key
    }

    /// State of the TEC, of the laser, and the fault that stopped them.
    pub fn state(&self) -> (TecState, LaserState, Option<Fault>) {
        (self.tec, self.laser, self.fault)
    }

    /// Temperature of the laser, unknown while the TEC is off or far from its set-point.
    pub fn temperature_mk(&self) -> Option<i32> {
        self.temperature_mk
    }

    /// Mean current asked to the DAC now, during a ramp as well.
    pub fn mean_ua(&self) -> u32 {
        self.mean_ua
    }

    /// True when nothing is powered: the only moment when the key may be read or written.
    pub fn idle(&self) -> bool {
        self.tec == TecState::Off && self.laser == LaserState::Off
    }

    /// Notes that the host has just sent a valid message.
    pub fn host_is_alive(&mut self, now: u32) {
        self.last_word = now;
    }

    /// Longest silence of the host while the laser is on.
    ///
    /// # Errors
    /// Refuses a value that would make the check useless or too sensitive.
    pub fn set_lease(&mut self, ms: u32) -> Result<(), Refusal> {
        if !LEASE_MS.contains(&ms) {
            return Err(Refusal::OutOfRange);
        }
        self.lease_ms = ms;
        Ok(())
    }

    /// Starts the TEC, or changes its temperature.
    ///
    /// # Errors
    /// Refused after a fault, without a valid key, or outside the limits of the key.
    pub fn tec_on(&mut self, target_mk: i32, now: u32) -> Result<(), Refusal> {
        let key = self.usable_key()?;
        if !(key.min_mk..=key.max_mk).contains(&target_mk) {
            return Err(Refusal::OutOfRange);
        }
        // Nothing is written before this line: a refused order must have no effect at all.
        self.target_mk = target_mk;
        if self.tec == TecState::Off {
            // Room temperature: the nearest guess before the first measurement.
            self.set_mk = 25_000.clamp(key.min_mk, key.max_mk);
            self.go_tec(TecState::Searching, now);
        } else if self.tec != TecState::Searching {
            self.go_tec(TecState::Moving, now);
        }
        Ok(())
    }

    /// Stops the TEC.
    ///
    /// # Errors
    /// Refused while the laser is on: it must not run without its regulation.
    pub fn tec_off(&mut self) -> Result<(), Refusal> {
        if self.laser != LaserState::Off {
            return Err(Refusal::LaserOn);
        }
        self.tec = TecState::Off;
        Ok(())
    }

    /// Starts the laser, or changes its mean current.
    ///
    /// # Errors
    /// Refused after a fault, before the temperature is stable, or above the limits of the key. Also when
    /// the present modulation would pass [`MAX_DEPTH_PERCENT`] of the new current: reduce it first.
    pub fn laser_on(&mut self, mean_ua: u32, now: u32) -> Result<(), Refusal> {
        let key = self.usable_key()?;
        // With the present modulation: the sum of both is what the laser receives.
        self.check_current(&key, mean_ua, self.modulation_ua)?;
        match self.laser {
            LaserState::Off if self.tec != TecState::Ready => return Err(Refusal::NotReady),
            LaserState::Off => self.go_laser(LaserState::Closing, now),
            LaserState::Opening => return Err(Refusal::NotReady),
            _ => {}
        }
        self.mean_target_ua = mean_ua;
        Ok(())
    }

    /// Stops the laser. Always accepted.
    pub fn laser_off(&mut self, now: u32) {
        if self.laser != LaserState::Off && self.laser != LaserState::Opening {
            self.go_laser(LaserState::Opening, now);
        }
    }

    /// Changes the peak current of the modulation. It is applied while the laser is `On`.
    ///
    /// `millihertz` is the frequency that the generator will use. A wrong one makes the check of the
    /// current too strict or too loose, but never changes the limits.
    ///
    /// # Errors
    /// Refused above the limits of the key or above [`MAX_DEPTH_PERCENT`], for the present mean current.
    /// While the laser is off the mean current is unknown: `laser_on` then checks the depth.
    pub fn set_modulation(&mut self, peak_ua: u32, millihertz: u32) -> Result<(), Refusal> {
        let key = self.key.map_err(Refusal::Key)?;
        if self.laser != LaserState::Off {
            self.check_current(&key, self.mean_target_ua, peak_ua)?;
        } else if peak_ua > key.max_peak_ua || peak_ua > key.range.modulation_full_scale_ua() {
            return Err(Refusal::OutOfRange);
        }
        (self.modulation_ua, self.modulation_mhz) = (peak_ua, millihertz);
        Ok(())
    }

    /// Forgets the last fault. Nothing starts again by itself.
    pub fn clear_fault(&mut self) {
        self.fault = None;
        self.bad = [0; 5];
    }

    /// To be called instead of [`Controller::step`] when the converters do not answer.
    pub fn step_blind(&mut self) -> Outputs {
        // A single failed exchange may be a disturbance of the bus.
        if self.persists(4, true) && !self.idle() {
            self.trip(Fault::Converters);
        }
        self.outputs = self.outputs_now();
        self.outputs
    }

    /// Computes the outputs for this instant. To be called every 10 ms or so.
    pub fn step(&mut self, inputs: &Inputs, now: u32) -> Outputs {
        // Limited, so that a step that comes late does not turn a slow ramp into a jump.
        let elapsed = now.wrapping_sub(self.last_step).min(100);
        self.last_step = now;
        self.bad[4] = 0;
        // Checks first: a step must never raise the current of a board that is already faulty.
        if let Err(fault) = self.check(inputs, now) {
            self.trip(fault);
        }
        if let Ok(key) = self.key {
            self.step_tec(&key, inputs, now, elapsed);
            self.step_laser(&key, now, elapsed);
        }
        self.outputs = self.outputs_now();
        self.outputs
    }

    // Everything below assumes that the checks of the orders are done.
    // ------------------------------------------------------------------ helpers

    /// Limits of the laser, if a start is allowed at all.
    fn usable_key(&self) -> Result<LaserKey, Refusal> {
        if self.fault.is_some() {
            return Err(Refusal::Faulted);
        }
        self.key.map_err(Refusal::Key)
    }

    /// The highest instant must stay below the limit, and the modulation be a small part of the mean.
    fn check_current(&self, key: &LaserKey, mean: u32, peak: u32) -> Result<(), Refusal> {
        // Saturating: with a wrapping sum a huge request would look small.
        let highest = mean.saturating_add(peak);
        let ok = mean > 0
            && mean <= key.max_mean_ua
            && highest <= key.max_peak_ua
            // After the check of the mean: a huge one would overflow here.
            && peak <= mean * MAX_DEPTH_PERCENT / 100
            && peak <= key.range.modulation_full_scale_ua();
        if ok { Ok(()) } else { Err(Refusal::OutOfRange) }
    }

    /// Enters a phase and restarts its two clocks.
    fn go_tec(&mut self, state: TecState, now: u32) {
        self.tec = state;
        self.tec_since = now;
        self.good_since = now;
    }

    /// Enters a phase without current. Those that need some set it afterwards.
    fn go_laser(&mut self, state: LaserState, now: u32) {
        self.laser = state;
        self.laser_since = now;
        self.mean_ua = 0;
    }

    /// Stops what the fault makes dangerous, at once.
    fn trip(&mut self, fault: Fault) {
        // The first fault is the cause; the next ones are usually its consequences.
        self.fault.get_or_insert(fault);
        self.laser = LaserState::Off;
        self.mean_ua = 0;
        // A laser that has just stopped is better at its regulated temperature, except when the
        // regulation itself is in doubt.
        if !matches!(
            fault,
            Fault::Current | Fault::LinkLost | Fault::LaserSupply | Fault::HardwareTrip
        ) {
            self.tec = TecState::Off;
        }
    }

    /// True when a condition has been bad for several readings in a row.
    fn persists(&mut self, index: usize, bad: bool) -> bool {
        self.bad[index] = if bad {
            self.bad[index].saturating_add(1)
        } else {
            0
        };
        self.bad[index] >= BAD_READINGS
    }

    /// Checks everything that must stay true while something is powered.
    fn check(&mut self, inputs: &Inputs, now: u32) -> Result<(), Fault> {
        if self.idle() {
            return Ok(());
        }
        // Digital faults first: they come from the hardware protection and say the real cause.
        if !inputs.thermistor_ok {
            return Err(Fault::Thermistor);
        }
        // Before that the latch is still held at rest by the low level of ON/OFF_LAS, so its
        // output says nothing.
        let started = !matches!(
            self.laser,
            LaserState::Off | LaserState::Closing | LaserState::Opening
        );
        if started && !inputs.armed {
            return Err(Fault::HardwareTrip);
        }
        // From here on the values are analog: one reading alone is not trusted.
        let input = scale::voltage_mv(Voltage::Supply, inputs.supply_12v);
        if self.persists(0, !INPUT_MV.contains(&input)) {
            return Err(Fault::InputSupply);
        }
        if self.laser == LaserState::Off {
            return Ok(());
        }
        let Ok(key) = self.key else {
            return Err(Fault::KeyLost);
        };
        if now.wrapping_sub(self.last_word) > self.lease_ms {
            return Err(Fault::LinkLost);
        }
        // Checked from the closing of the relays on, hence before the first current.
        let supply = scale::voltage_mv(Voltage::Supply, inputs.laser_supply);
        let allowed = u32::from(key.supply_min_mv)..=u32::from(key.supply_max_mv);
        if self.persists(1, !allowed.contains(&supply)) {
            return Err(Fault::LaserSupply);
        }
        // 1 K of margin: the limit of the key is also a valid set-point.
        let inside = self
            .temperature_mk
            .is_some_and(|t| (key.min_mk - 1_000..=key.max_mk + 1_000).contains(&t));
        if self.persists(2, !inside) {
            return Err(Fault::Temperature);
        }
        let bad = started && !self.current_is_right(key.range, inputs.laser_current, &key, now);
        if self.persists(3, bad) {
            return Err(Fault::Current);
        }
        Ok(())
    }

    /// Compares the measured current with the limit of the key, then with the set-point.
    fn current_is_right(&self, range: Range, code: i16, key: &LaserKey, now: u32) -> bool {
        let measured = scale::laser_current_ua(range, code);
        let ripple = self.readback_ripple_ua();
        // 2 mA cover the usual offsets of the amplifiers, 5 % the uncalibrated gains.
        let limit = key.max_mean_ua / 20 * 21 + 2_000 + ripple;
        // The absolute limit has no delay: it holds during ramps as well.
        if code >= scale::ADC_SATURATED || measured > limit {
            return false;
        }
        // The read-back is a few milliseconds late, which only matters just after a change.
        let settled = now.wrapping_sub(self.laser_since) >= TEST_MS / 2;
        // A steady current is compared closely, with or without modulation. 3 mA cover the worst offsets of U21
        // and U28 with their drift, and the input current of U28 in R12 (2.8 mA together); 1.5 % the
        // resistors, the reference and the ADC (0.8 %). R23 does not count: it makes the current and measures it.
        // The laser current was once 4.9 % too low on every board, and 10 % did not see it.
        let steady = now.wrapping_sub(self.steady_since) >= TEST_MS / 2;
        let accepted = if steady {
            self.mean_ua * 3 / 200 + 3_000 + ripple
        } else {
            // Ramp: the read-back is late.
            self.mean_ua / 10 + 2_000 + ripple
        };
        !settled || measured.abs_diff(self.mean_ua) <= accepted
    }

    /// Largest part of the modulation that one reading can still show, in microamperes.
    ///
    /// The mean of a sine over a time T is at most `peak / (pi x f x T)`: 9 % at 2 kHz, everything below
    /// 177 Hz. Averaging several readings would not be safe: they come every 13 ms, so at 77 Hz they
    /// all fall on the same point of the sine, and their mean is as wrong as one of them.
    fn readback_ripple_ua(&self) -> u32 {
        if self.outputs.modulation_q31 == 0 {
            return 0;
        }
        let turns = core::f32::consts::PI * AVERAGING_S * self.modulation_mhz as f32 / 1_000.0;
        // Never more than the modulation itself, also for a frequency of zero.
        (self.modulation_ua as f32 / turns.max(1.0)) as u32
    }

    /// Moves the set-point of the TEC and follows its error. The regulation itself is analog, in
    /// U11: a program that stops does not disturb it.
    fn step_tec(&mut self, key: &LaserKey, inputs: &Inputs, now: u32, elapsed: u32) {
        if self.tec == TecState::Off {
            self.temperature_mk = None;
            return;
        }
        // The measurement answers to the set-point of the previous step.
        let ratio = scale::tec_ratio(self.outputs.tec_code, inputs.delta_t);
        let measured = ratio
            .and_then(|r| key.thermistor.celsius(r))
            .map(|c| (c * 1_000.0) as i32);
        self.temperature_mk = measured;
        let age = now.wrapping_sub(self.tec_since);
        match (self.tec, measured) {
            // The first readings come from before the relay closed or the DAC settled.
            (TecState::Searching, _) if age < 200 => {}
            (TecState::Searching, Some(t)) => {
                self.set_mk = t.clamp(key.min_mk, key.max_mk);
                self.go_tec(TecState::Moving, now);
            }
            (TecState::Searching, None) => {
                if age > SEARCH_LIMIT_MS {
                    return self.trip(Fault::Thermistor);
                }
                // The amplifier is saturated: walk towards the thermistor until it is not.
                // High means a high resistance, hence a sensor colder than the set-point.
                let walk = 10 * elapsed as i32;
                self.set_mk += if inputs.delta_t > 12_000 { -walk } else { walk };
                self.set_mk = self.set_mk.clamp(key.min_mk, key.max_mk);
            }
            // The temperature follows the ramp with a small delay, so its error is not checked
            // here.
            (TecState::Moving, _) => {
                self.set_mk = approach(
                    self.set_mk,
                    self.target_mk,
                    (TEC_MK_PER_S * elapsed / 1_000) as i32,
                );
                if self.set_mk == self.target_mk {
                    self.go_tec(TecState::Settling, now);
                }
            }
            (TecState::Settling, _) => {
                if !measured.is_some_and(|t| (t - self.target_mk).abs() <= READY_ERROR_MK) {
                    self.good_since = now;
                }
                if now.wrapping_sub(self.good_since) >= READY_TIME_MS {
                    self.tec = TecState::Ready;
                } else if age > SETTLE_LIMIT_MS {
                    self.trip(Fault::Temperature);
                }
            }
            // Back to waiting, without a fault: a change of the current also heats the laser. A
            // running laser goes on, within the limits of the key, for the time allowed to settle.
            (TecState::Ready, _) => {
                if !measured.is_some_and(|t| (t - self.target_mk).abs() <= LOST_ERROR_MK) {
                    self.go_tec(TecState::Settling, now);
                }
            }
            (TecState::Off, _) => {}
        }
    }

    /// Goes through the phases of the laser.
    fn step_laser(&mut self, key: &LaserKey, now: u32, elapsed: u32) {
        let age = now.wrapping_sub(self.laser_since);
        match self.laser {
            LaserState::Off => {}
            // The relays are slow and bounce a little: no current may flow until they are quiet.
            LaserState::Closing => {
                if age >= CLOSING_MS {
                    // A tenth of the limit first: if a jumper is wrong, the current is three
                    // times too high here, which is still harmless.
                    self.go_laser(LaserState::Testing, now);
                    self.mean_ua = self.mean_target_ua.min(key.max_mean_ua / 10);
                    self.steady_since = now;
                }
            }
            // The current is compared by `check`, which stops everything if it is wrong. Reaching
            // this delay therefore means that it is right.
            LaserState::Testing => {
                if age >= TEST_MS {
                    self.laser = LaserState::On;
                }
            }
            LaserState::On => {
                let step = (LASER_UA_PER_MS * elapsed) as i32;
                // Both values are below 1.5 million: the conversions are exact.
                let next = approach(self.mean_ua as i32, self.mean_target_ua as i32, step) as u32;
                if next != self.mean_ua {
                    self.steady_since = now;
                }
                self.mean_ua = next;
            }
            LaserState::Opening => {
                if age >= OPENING_MS {
                    self.laser = LaserState::Off;
                }
            }
        }
    }

    /// Translates the phases into levels. The only place that does it, so that a phase cannot leave
    /// a pin in a forgotten state.
    fn outputs_now(&self) -> Outputs {
        let Ok(key) = self.key else {
            return Outputs::SAFE;
        };
        let tec_on = self.tec != TecState::Off;
        let lit = matches!(self.laser, LaserState::Testing | LaserState::On);
        // The modulation waits for the end of the ramp: its limits were checked with the final
        // mean current, not with the ones in between. It also waits for the check of this current.
        let modulated = self.laser == LaserState::On
            && self.mean_ua == self.mean_target_ua
            && self.last_step.wrapping_sub(self.steady_since) >= CHECK_MS;
        Outputs {
            tec_on,
            laser_relays: self.laser != LaserState::Off,
            laser_inhibit: !lit,
            tec_code: if tec_on {
                key.thermistor.dac_code(self.set_mk as f32 / 1_000.0)
            } else {
                0
            },
            laser_code: if lit {
                scale::laser_code(key.range, self.mean_ua)
            } else {
                0
            },
            modulation_q31: if modulated {
                scale::modulation_q31(key.range, self.modulation_ua)
            } else {
                0
            },
        }
    }
}

/// Moves a value towards its target by one step at most.
fn approach(value: i32, target: i32, step: i32) -> i32 {
    value + (target - value).clamp(-step, step)
}

/// In their own file: the model of the board is as long as this module.
#[cfg(test)]
mod tests;

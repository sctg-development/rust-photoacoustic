// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Temperature of the gas cell: a Peltier cools, a resistor heats, never both.
//!
//! The cell is a heavy block of steel: minutes matter, not milliseconds. A proportional and
//! integral regulation is enough, and its gains are starting values, to be set on a real cell.
//!
//! The board already makes "both on" impossible and a thermostat cuts everything when it is too
//! hot. This module adds what they cannot know: a broken sensor, or a hot side without a fan.
//!
//! How the power is computed at each step:
//!
//! 1. a broken sensor or a temperature out of its limits stops everything until the next order;
//! 2. the proportional part follows the error: full power 5 K away from the target;
//! 3. the integral adds slowly what the losses of the cell need, and waits while the power is at
//!    its limit;
//! 4. the cooling is reduced when the hot side of the Peltier is near its own limit;
//! 5. a change of direction waits one second without power.
//!
//! To set the gains on the real cell: record `cell_mk` and `cell_drive` during a step of 5 K. If the
//! temperature oscillates, reduce `GAIN_PER_K`; if it comes back too slowly, reduce `INTEGRAL_S`.
//!
//! The cell and the laser share nothing but the 12 V input: a fault here never stops the laser, and
//! the host decides whether a measurement with a wrong gas temperature is worth keeping.

use crate::protocol::{CellFault, Refusal};
use crate::settings::CellSensors;

/// Power given to the cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drive {
    /// Nothing.
    Off,
    /// Peltier, duty cycle in thousandths, made by a 100 kHz signal.
    Cool(u16),
    /// Resistor, on or off for this step.
    Heat(bool),
}

/// Accepted set-points: the gas must not condense, and the glue of the cell must hold.
const TARGET_MK: core::ops::RangeInclusive<i32> = 5_000..=65_000;
/// The heating stops above this temperature, below the one of the thermostat.
pub(crate) const CELL_LIMIT_C: f32 = 75.0;
/// Above it the Peltier heats more than it cools, and then destroys itself.
pub(crate) const SINK_LIMIT_C: f32 = 70.0;
/// Full power for an error of 5 K.
const GAIN_PER_K: f32 = 0.2;
/// Time constant of the integral.
const INTEGRAL_S: f32 = 300.0;
/// Below 2 % of power nothing is switched on, to avoid useless changes of direction.
const DEAD_BAND: f32 = 0.02;
/// Period of the slow switching of the resistor. Its edges stay far from the audio band.
const HEAT_PERIOD_MS: u32 = 1_000;
/// Rest between cooling and heating: the coil of the Peltier filter must be empty.
const REST_MS: u32 = 1_000;

/// Regulation of the gas cell.
pub struct Cell {
    /// Set-point, `None` while the regulation is stopped.
    target_mk: Option<i32>,
    /// Thermistors in use. Without them no temperature is known and no power is given.
    sensors: Option<CellSensors>,
    /// Memory of the regulation, as a fraction of the full power: what is needed to hold the
    /// temperature once the error is zero.
    integral: f32,
    /// Last power given, from -1 (full cooling) to 1 (full heating).
    power: f32,
    /// Sign of the last power given, and time since it stopped.
    direction: f32,
    rest_ms: u32,
    /// Position inside the period of the resistor.
    phase_ms: u32,
    /// Reason of the last stop, kept until the next order so that the host can read it.
    fault: Option<CellFault>,
    /// Last temperatures, only kept for the host.
    cell_mk: Option<i32>,
    sink_mk: Option<i32>,
}

impl Cell {
    /// Stopped, with the thermistors that the board remembers.
    pub fn new(sensors: Option<CellSensors>) -> Self {
        Self {
            target_mk: None,
            sensors,
            integral: 0.0,
            power: 0.0,
            direction: 0.0,
            rest_ms: REST_MS,
            phase_ms: 0,
            fault: None,
            cell_mk: None,
            sink_mk: None,
        }
    }

    /// Changes the set-point, or stops with `None`. A new set-point also clears the last fault.
    ///
    /// # Errors
    /// Refuses a temperature that the cell cannot stand.
    pub fn set_target(&mut self, target_mk: Option<i32>) -> Result<(), Refusal> {
        // Said at once: otherwise the host would only see a sensor fault later, and look for a
        // broken wire.
        if target_mk.is_some() && self.sensors.is_none() {
            return Err(Refusal::CellSensorsUnknown);
        }
        if target_mk.is_some_and(|t| !TARGET_MK.contains(&t)) {
            return Err(Refusal::OutOfRange);
        }
        if target_mk.is_none() || self.target_mk.is_none() {
            self.integral = 0.0;
        }
        self.target_mk = target_mk;
        // A person has read the fault, since a new order comes.
        self.fault = None;
        Ok(())
    }

    /// Thermistors in use, so that the host can show them and compare them with the real ones.
    pub fn sensors(&self) -> Option<CellSensors> {
        self.sensors
    }

    /// Changes the thermistors. The regulation stops: its target was given for the old ones.
    pub fn set_sensors(&mut self, sensors: Option<CellSensors>) {
        *self = Self::new(sensors);
    }

    /// True while a temperature is asked, even if no power is needed at this moment.
    ///
    /// The power alone does not tell it: it is zero each time the cell is exactly at its set-point.
    pub fn active(&self) -> bool {
        self.target_mk.is_some()
    }

    /// Temperatures of the cell and of the hot side.
    pub fn temperatures_mk(&self) -> (Option<i32>, Option<i32>) {
        (self.cell_mk, self.sink_mk)
    }

    /// Power in thousandths, negative when it cools, and the reason of the last stop.
    pub fn state(&self) -> (i16, Option<CellFault>) {
        ((self.power * 1_000.0) as i16, self.fault)
    }

    /// Computes the power for the next `elapsed_ms` from both divider ratios.
    pub fn step(&mut self, cell_ratio: f32, sink_ratio: f32, elapsed_ms: u32) -> Drive {
        let (cell, sink) = match &self.sensors {
            Some(s) => (
                s.cell.law.celsius(cell_ratio),
                s.sink.law.celsius(sink_ratio),
            ),
            // Unknown sensors are treated below like broken ones.
            None => (None, None),
        };
        self.cell_mk = cell.map(|c| (c * 1_000.0) as i32);
        self.sink_mk = sink.map(|c| (c * 1_000.0) as i32);
        self.power = 0.0;
        // The temperatures above are computed even when it is stopped: the host displays them.
        let Some(target) = self.target_mk else {
            return self.rest(elapsed_ms);
        };
        let (cell, sink) = match (cell, sink) {
            (None, _) => return self.stop(CellFault::CellSensor),
            (_, None) => return self.stop(CellFault::SinkSensor),
            (Some(c), _) if c > CELL_LIMIT_C => return self.stop(CellFault::CellTooHot),
            (_, Some(s)) if s > SINK_LIMIT_C => return self.stop(CellFault::SinkTooHot),
            (Some(cell), Some(sink)) => (cell, sink),
        };
        // Positive when the cell is too cold, so a positive power means heating everywhere below.
        let error = target as f32 / 1_000.0 - cell;
        let wanted = GAIN_PER_K * error + self.integral;
        // The integral only moves when the power is not at its end: a cold start of an hour
        // would otherwise store an hour of heating and overshoot by many degrees.
        if wanted.abs() < 1.0 {
            self.integral += GAIN_PER_K * error * elapsed_ms as f32 / 1_000.0 / INTEGRAL_S;
        }
        // Beyond full power there is nothing more to give.
        let mut power = wanted.clamp(-1.0, 1.0);
        // Less cooling when the hot side comes near its limit, down to nothing at the limit.
        power = power.max(-((SINK_LIMIT_C - sink) / 10.0).clamp(0.0, 1.0));
        if power.abs() < DEAD_BAND || (power * self.direction < 0.0 && self.rest_ms < REST_MS) {
            return self.rest(elapsed_ms);
        }
        self.power = power;
        // Remembered after the power stops: this is what tells that the next one is in the other
        // direction.
        self.direction = power;
        self.rest_ms = 0;
        if power < 0.0 {
            // The Peltier gets a fast signal smoothed by a coil: a slow one would make it expand
            // and shrink at each period, and break its solder joints.
            return Drive::Cool((-power * 1_000.0) as u16);
        }
        // The resistor does not mind, so it is simply on during a share of each second.
        self.phase_ms = (self.phase_ms + elapsed_ms) % HEAT_PERIOD_MS;
        Drive::Heat((self.phase_ms as f32) < power * HEAT_PERIOD_MS as f32)
    }

    /// Gives no power for this step and counts the time without power, which allows the other
    /// direction.
    fn rest(&mut self, elapsed_ms: u32) -> Drive {
        self.rest_ms = self.rest_ms.saturating_add(elapsed_ms);
        Drive::Off
    }

    /// Stops until a new order. A regulation that starts again alone after a sensor fault would
    /// hide a bad contact, until the day when it fails on the hot side.
    fn stop(&mut self, fault: CellFault) -> Drive {
        self.fault = Some(fault);
        self.target_mk = None;
        self.integral = 0.0;
        Drive::Off
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::sample;

    /// Ratio of the cell and of the hot side at a temperature. The two sensors differ on
    /// purpose: a regulation that exchanges them does not pass these tests.
    fn at_cell(celsius: f32) -> f32 {
        sample().cell.law.ratio(celsius)
    }

    /// Same for the hot side of the Peltier.
    fn at_sink(celsius: f32) -> f32 {
        sample().sink.law.ratio(celsius)
    }

    /// One step with real temperatures.
    fn step(cell: &mut Cell, at: f32, sink: f32) -> Drive {
        cell.step(at_cell(at), at_sink(sink), 100)
    }

    /// A sign error here would drive the cell away from its target: the first thing to check.
    #[test]
    fn heats_when_cold_and_cools_when_hot() {
        let mut cell = Cell::new(Some(sample()));
        assert_eq!(step(&mut cell, 20.0, 25.0), Drive::Off);
        cell.set_target(Some(40_000)).unwrap();
        assert_eq!(step(&mut cell, 20.0, 25.0), Drive::Heat(true));
        let mut cell = Cell::new(Some(sample()));
        cell.set_target(Some(40_000)).unwrap();
        assert_eq!(step(&mut cell, 60.0, 25.0), Drive::Cool(1_000));
    }

    /// The hardware selects the element with a single wire; changing it under current would send
    /// the energy of the coil into the wrong one.
    #[test]
    fn rests_between_heating_and_cooling() {
        let mut cell = Cell::new(Some(sample()));
        cell.set_target(Some(40_000)).unwrap();
        step(&mut cell, 20.0, 25.0);
        let rests = (0..20)
            .take_while(|_| step(&mut cell, 60.0, 25.0) == Drive::Off)
            .count();
        assert_eq!(rests, 10);
    }

    /// The tolerance of one step comes from the period, which only has ten of them.
    #[test]
    fn heating_power_is_the_share_of_the_time() {
        let mut cell = Cell::new(Some(sample()));
        cell.set_target(Some(40_000)).unwrap();
        // 2 K below: 40 % of the time.
        let on = (0..10)
            .filter(|_| step(&mut cell, 38.0, 25.0) == Drive::Heat(true))
            .count();
        assert!((3..=5).contains(&on), "{on}");
    }

    /// Each case also checks the next step with healthy sensors: nothing may start again.
    #[test]
    fn faults_stop_until_a_new_order() {
        let cases = [
            (0.99, 0.5, CellFault::CellSensor),
            (0.5, 0.001, CellFault::SinkSensor),
            (at_cell(80.0), 0.5, CellFault::CellTooHot),
            (0.5, at_sink(75.0), CellFault::SinkTooHot),
        ];
        for (cell_ratio, sink_ratio, fault) in cases {
            let mut cell = Cell::new(Some(sample()));
            cell.set_target(Some(40_000)).unwrap();
            assert_eq!(cell.step(cell_ratio, sink_ratio, 100), Drive::Off);
            assert_eq!(cell.state(), (0, Some(fault)));
            assert_eq!(step(&mut cell, 20.0, 25.0), Drive::Off);
        }
    }

    /// At 65 degrees half of the margin is left, hence half of the power.
    #[test]
    fn a_hot_sink_reduces_the_cooling() {
        let mut cell = Cell::new(Some(sample()));
        cell.set_target(Some(30_000)).unwrap();
        let Drive::Cool(duty) = step(&mut cell, 60.0, 65.0) else {
            panic!("must cool")
        };
        assert!((450..=550).contains(&duty), "{duty}");
    }

    /// Two hours of a simple thermal model. It does not replace a test on the real cell, but it
    /// shows that the gains are stable and that the integral does not run away during the warm-up.
    #[test]
    fn reaches_the_target_without_a_large_overshoot() {
        // Rough model: 20 W per kelvin-minute block, 30 W heater, losses to a room at 20 degrees.
        let (mut cell, mut t, mut top) = (Cell::new(Some(sample())), 20.0_f32, 0.0_f32);
        cell.set_target(Some(40_000)).unwrap();
        for _ in 0..72_000 {
            let watts = match step(&mut cell, t, 25.0) {
                Drive::Heat(true) => 30.0,
                Drive::Cool(duty) => -20.0 * f32::from(duty) / 1_000.0,
                _ => 0.0,
            };
            t += (watts - 0.4 * (t - 20.0)) / 900.0 * 0.1;
            top = top.max(t);
        }
        assert!((t - 40.0).abs() < 0.2, "ends at {t}");
        assert!(top < 42.0, "overshoot to {top}");
    }

    /// Never a guess: without the model of the sensors nothing is measured and nothing starts.
    #[test]
    fn unknown_sensors_give_no_power() {
        // The state of every new board.
        let mut cell = Cell::new(None);
        assert_eq!(
            cell.set_target(Some(40_000)),
            Err(Refusal::CellSensorsUnknown)
        );
        assert_eq!(cell.step(0.5, 0.5, 100), Drive::Off);
        // No number is better than a wrong one on the screen of the host.
        assert_eq!(cell.temperatures_mk(), (None, None));
        // Changing them stops the regulation, and the new ones are used at once.
        cell.set_sensors(Some(sample()));
        cell.set_target(Some(40_000)).unwrap();
        assert!(cell.active());
        cell.set_sensors(Some(sample()));
        assert!(!cell.active());
        assert_eq!(cell.sensors(), Some(sample()));
    }

    #[test]
    fn unreasonable_targets_are_refused() {
        // The refusal comes from the value alone: the sensors are configured here. To stop is
        // always accepted, for the same reason as for the laser.
        let mut cell = Cell::new(Some(sample()));
        assert_eq!(cell.set_target(Some(90_000)), Err(Refusal::OutOfRange));
        assert_eq!(cell.set_target(None), Ok(()));
    }
}

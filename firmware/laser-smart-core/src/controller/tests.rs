// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Tests of the state machine against a small model of the board and of its laser.
//!
//! The model computes the codes of the converters from the outputs, with the same dividers as
//! the schematic, so that a sign error between the two directions is visible.
//!
//! What the model contains:
//!
//! | Part | Model |
//! |---|---|
//! | current source | proportional to the code of the DAC, for the range of the jumper JP2 |
//! | read-back | proportional to the current, for the range of the jumper JP4 |
//! | relays, transistor, latch | each one alone is enough to cut the current |
//! | TEC | brings the laser to its set-point with a time constant of 0.3 s |
//! | host | speaks at each period, until a test makes it silent |
//!
//! What it does not contain, and which only a real board can show: the noise, the offsets of the
//! amplifiers, the bounce of the relays, the real thermal mass of a laser and the oscillations of
//! the TEC loop. A test that passes here proves the logic, not the electronics.
//!
//! To add a protection: add a case to `each_fault_cuts_the_laser` first and see it fail, then write
//! the check in `Controller::check`. A test that has never failed proves nothing.
//!
//! Two habits keep these tests useful. They read the outputs, which act on a real laser, and not
//! only the name of the state. And they look at the current during the whole test: a protection that
//! works in the end but lets a short pulse through would burn a laser and pass a lazier test.
//!
//! How to read a test: `Bench::lit` gives a laser that runs at 100 mA and 25 degrees with the key
//! of `key::sample` (120 mA mean, 150 mA peak, 15 to 35 degrees, supply from 3.3 to 4.2 V). The test
//! changes one thing, lets some time pass with `run`, then looks at the fault and at the outputs.
//!
//! A failure usually shows one of three things:
//!
//! | Message | Where to look |
//! |---|---|
//! | `NotReady` from an `unwrap` | the TEC did not become stable: a sign or a scale is wrong |
//! | another fault than the expected one | the order of the checks in `Controller::check` |
//! | the assertion inside `run` | the current went over the limit, even for one period |
//!
//! The delays are written in simulated time: 12 s of warm-up take less than a millisecond here, so
//! long scenarios cost nothing and there is no reason to shorten the real delays for the tests.
//!
//! Limits of the comparison between the model and the board:
//!
//! - the measurements are perfect, while the real ones have an error of about 1 %; the accepted
//!   differences in the controller are wide enough for it, but only a board can confirm this;
//! - all the inputs are read at the same instant here, against 13 ms on the board;
//! - the hardware latch reacts here only when a test says so, because its limit depends on a
//!   resistor of the key and not on the program;
//! - the laser voltage is not modelled: it is displayed, and no decision depends on it.
//!
//! Every number of a scenario is chosen away from the limits by a clear margin, except where the
//! limit itself is tested. A test that fails one day out of ten because of a rounding would soon be
//! ignored, and the real failure with it.

use super::*;
use crate::key::sample;

/// Period of the simulation, the one of the firmware.
///
/// The real loop lasts about 13 ms. Every delay is computed from the clock and not from the number
/// of steps, so the difference does not matter.
const PERIOD: u32 = 10;

/// Usual frequency of the modulation in thousandths of a hertz, the highest that the manual recommends.
const KHZ_2: u32 = 2_000_000;

/// Board, laser and host.
struct Bench {
    /// What is tested.
    controller: Controller,
    /// Simulated clock in milliseconds.
    now: u32,
    /// Last decision, seen by the model as the state of the pins.
    out: Outputs,
    /// Real temperature of the laser in degrees Celsius.
    laser_c: f32,
    /// Real position of the jumpers, which can differ from the key.
    set_jumper: Range,
    read_jumper: Range,
    /// Position of the DIP switch SW1.
    laser_supply_mv: f32,
    /// 12 V input.
    input_mv: f32,
    /// Level of FAULT_TEC.
    thermistor_ok: bool,
    /// False once the hardware protection has tripped.
    armed: bool,
    /// The host sends a message at each period.
    host: bool,
    /// Error added to the measured current, in microamperes.
    extra_ua: f32,
    /// Real gain of the current source divided by the one of the schematic.
    gain: f32,
}

impl Bench {
    /// Healthy board in a room at 21 degrees, everything off, with the right key.
    fn new() -> Self {
        let mut controller = Controller::new();
        controller.set_key(Ok(sample()));
        Self {
            controller,
            now: 0,
            out: Outputs::SAFE,
            laser_c: 21.0,
            set_jumper: Range::Low,
            read_jumper: Range::Low,
            laser_supply_mv: 3_700.0,
            input_mv: 12_000.0,
            thermistor_ok: true,
            armed: true,
            host: true,
            extra_ua: 0.0,
            gain: 1.0,
        }
    }

    /// Real current of the laser: zero as soon as one of the three barriers is closed.
    fn current_ua(&self) -> f32 {
        if self.out.laser_inhibit || !self.out.laser_relays || !self.armed {
            return 0.0;
        }
        f32::from(self.out.laser_code) / 65_536.0
            * self.set_jumper.full_scale_ua() as f32
            * self.gain
            + self.extra_ua
    }

    fn inputs(&self) -> Inputs {
        let law = sample().thermistor;
        // Same order as U12: thermistor minus set-point. The limits are its supplies, so the model
        // also saturates far from the set-point, like the real amplifier.
        let error = law.ratio(self.laser_c) - f32::from(self.out.tec_code) / 65_536.0;
        let delta_volts = (2.5 + 10.09 * 2.5 * error).clamp(0.0, 5.0);
        // Volts per ampere, written again from the schematic instead of calling the tested module:
        // an error in `scale` would otherwise be the same on both sides, and invisible.
        let readback = match self.read_jumper {
            Range::Low => 18.447,
            Range::High => 5.556,
        };
        // Beyond 3.3 V the converter is limited by its own supply.
        let code = |volts: f32| (volts / 125e-6).min(26_400.0) as i16;
        Inputs {
            laser_current: code(self.current_ua() * 1e-6 * readback * 0.6),
            delta_t: code(delta_volts * 0.6),
            tec_current: 0,
            supply_12v: code(self.input_mv / 1_000.0 / 4.9),
            laser_wires: [0, 0],
            laser_supply: code(self.laser_supply_mv / 1_000.0 / 4.9),
            thermistor_ok: self.thermistor_ok,
            armed: self.armed,
        }
    }

    /// Lets the time pass, one period at a time, and checks the current at each of them.
    fn run(&mut self, ms: u32) {
        for _ in 0..ms / PERIOD {
            self.now += PERIOD;
            if self.host {
                self.controller.host_is_alive(self.now);
            }
            let inputs = self.inputs();
            self.out = self.controller.step(&inputs, self.now);
            if self.out.tec_on {
                // The laser follows the set-point in about 0.3 s.
                let set = sample()
                    .thermistor
                    .celsius(f32::from(self.out.tec_code) / 65_536.0)
                    .unwrap();
                // What a real TEC loop does: it brings the thermistor to the ratio given by the
                // DAC.
                self.laser_c += (set - self.laser_c) * 0.03;
            }
            // Holds at any time, whatever the test does.
            assert!(
                // 150 mA is the peak limit of the key. The exceptions are the tests that break the
                // board on purpose.
                self.current_ua() <= 160_000.0
                    || self.extra_ua > 0.0
                    || self.set_jumper == Range::High
            );
        }
    }

    /// Reason of the last automatic stop.
    fn fault(&self) -> Option<Fault> {
        self.controller.state().2
    }

    /// Laser on at 100 mA with a stable temperature.
    ///
    /// The usual starting point of the fault tests: they must all begin from a really running
    /// laser.
    fn lit() -> Self {
        let mut bench = Self::new();
        bench.controller.tec_on(25_000, 0).unwrap();
        bench.run(12_000);
        assert_eq!(bench.controller.state().0, TecState::Ready);
        bench.controller.laser_on(100_000, bench.now).unwrap();
        bench.run(2_000);
        assert_eq!(
            bench.controller.state(),
            (TecState::Ready, LaserState::On, None)
        );
        bench
    }
}

/// The complete life of a session, with the order of the outputs at the stop. Opening the relays
/// under current would give a voltage spike on the wires of the laser.
#[test]
fn normal_start_and_stop() {
    let mut bench = Bench::lit();
    assert!((bench.current_ua() - 100_000.0).abs() < 100.0);
    assert!((bench.controller.temperature_mk().unwrap() - 25_000).abs() < 50);
    assert_eq!(bench.controller.tec_off(), Err(Refusal::LaserOn));
    // Everything below is about the order of the stop, not only its result.
    bench.controller.laser_off(bench.now);
    bench.run(10);
    // Current first, relays afterwards.
    assert!(bench.out.laser_inhibit && bench.out.laser_relays && bench.out.laser_code == 0);
    bench.run(30);
    assert!(!bench.out.laser_relays);
    bench.controller.tec_off().unwrap();
    bench.run(10);
    assert_eq!(bench.out, Outputs::SAFE);
}

/// The amplifier is saturated at the start here: only the direction of the error is known, so both
/// sides must be tried.
#[test]
fn finds_a_temperature_far_from_the_first_guess() {
    // Almost 10 degrees on each side of the first guess of 25 degrees.
    for start in [15.5, 34.5] {
        let mut bench = Bench::new();
        bench.laser_c = start;
        bench.controller.tec_on(25_000, 0).unwrap();
        bench.run(20_000);
        assert_eq!(bench.controller.state().0, TecState::Ready, "from {start}");
    }
}

/// A thermal shock can break the chip of a laser away from its support.
#[test]
fn the_set_point_moves_slowly() {
    let mut bench = Bench::lit();
    bench.controller.tec_on(30_000, bench.now).unwrap();
    // One second of ramp at 1 K/s, and a small margin for the model.
    let before = bench.laser_c;
    bench.run(1_000);
    assert!(bench.laser_c - before < 1.1);
    bench.run(12_000);
    assert_eq!(bench.controller.state().0, TecState::Ready);
}

/// A refused order must also say why: the host shows this reason to a person.
#[test]
fn orders_outside_the_limits_are_refused() {
    let mut bench = Bench::new();
    let c = &mut bench.controller;
    assert_eq!(c.tec_on(50_000, 0), Err(Refusal::OutOfRange));
    assert_eq!(c.laser_on(130_000, 0), Err(Refusal::OutOfRange));
    assert_eq!(c.laser_on(0, 0), Err(Refusal::OutOfRange));
    assert_eq!(c.laser_on(50_000, 0), Err(Refusal::NotReady));
    assert_eq!(c.set_modulation(200_000, KHZ_2), Err(Refusal::OutOfRange));
    assert_eq!(c.set_lease(10), Err(Refusal::OutOfRange));
    assert_eq!(c.set_lease(1_000), Ok(()));
    c.set_key(Err(KeyError::Checksum));
    assert_eq!(c.tec_on(25_000, 0), Err(Refusal::Key(KeyError::Checksum)));
}

/// A resistor on the output of the DAC once took 4.9 % of the current of every board, and nothing
/// reported it. The laser then emits on another wavelength, next to the gas line.
#[test]
fn a_small_error_of_the_mean_current_is_reported() {
    // Modulation asked from the start, as a host does: the sine wave must not hide the error.
    for modulation in [0, 30_000] {
        for (gain, extra_ua, fault) in [
            (0.951, 0.0, Some(Fault::Current)),
            (1.049, 0.0, Some(Fault::Current)),
            // Worst sum of the tolerances of a good board, in both directions: never a false alarm.
            (0.992, -2_800.0, None),
            (1.008, 2_800.0, None),
        ] {
            let mut bench = Bench::new();
            (bench.gain, bench.extra_ua) = (gain, extra_ua);
            bench.controller.tec_on(25_000, 0).unwrap();
            // The offset belongs to the laser: no current flows yet, so nothing is seen here.
            bench.run(12_000);
            bench.controller.laser_on(100_000, bench.now).unwrap();
            bench.controller.set_modulation(modulation, KHZ_2).unwrap();
            bench.run(2_000);
            assert_eq!(bench.fault(), fault, "{gain} {extra_ua} {modulation}");
            assert_eq!(
                bench.out.modulation_q31 > 0,
                fault.is_none() && modulation > 0
            );
        }
    }
}

/// Each order alone may be acceptable and their sum not: a check of each one would let the laser burn.
#[test]
fn modulation_respects_the_peak_and_the_depth() {
    let mut bench = Bench::lit();
    // 30 % of 100 mA, exactly and just above.
    let c = &mut bench.controller;
    assert_eq!(c.set_modulation(30_001, KHZ_2), Err(Refusal::OutOfRange));
    c.set_modulation(30_000, KHZ_2).unwrap();
    bench.run(10);
    assert!(bench.out.modulation_q31 > 0);
    // Less mean current makes the same modulation too deep.
    let now = bench.now;
    let c = &mut bench.controller;
    assert_eq!(c.laser_on(99_000, now), Err(Refusal::OutOfRange));
    // 120 mA and 30 mA are the limit of the key, 150 mA. One microampere more is refused, although it
    // is only 25 % of the mean: the two rules are independent.
    c.laser_on(120_000, now).unwrap();
    assert_eq!(c.set_modulation(30_001, KHZ_2), Err(Refusal::OutOfRange));
    // The way to go down: modulation first. None of it flows during the ramp.
    c.set_modulation(18_000, KHZ_2).unwrap();
    c.laser_on(60_000, now).unwrap();
    bench.run(10);
    assert_eq!(bench.out.modulation_q31, 0);
    bench.run(1_000);
    assert!(bench.out.modulation_q31 > 0);
    assert_eq!(bench.fault(), None);
}

/// While the laser is off the mean current is unknown, so the depth can only be refused at the start.
#[test]
fn a_modulation_prepared_too_deep_prevents_the_start() {
    let mut bench = Bench::new();
    bench.controller.tec_on(25_000, 0).unwrap();
    bench.run(12_000);
    bench.controller.set_modulation(31_000, KHZ_2).unwrap();
    assert_eq!(
        bench.controller.laser_on(100_000, bench.now),
        Err(Refusal::OutOfRange)
    );
    bench.controller.set_modulation(30_000, KHZ_2).unwrap();
    bench.controller.laser_on(100_000, bench.now).unwrap();
}

/// The modulation once made the program accept 42 mA of error on 100 mA. A reading only follows a slow
/// sine wave: a fast one is averaged by the converter, and must not hide a wrong mean current.
#[test]
fn a_drift_under_modulation_is_reported() {
    // Extreme values of the readings, on both sides of the mean, that a good board gives: 1.8 ms of
    // average at 2 kHz, and nothing averaged at 50 Hz. Then an error of the mean that must be seen.
    for (millihertz, ripple, drift) in [(KHZ_2, 2_600.0, 10_000.0), (50_000, 29_900.0, 65_000.0)] {
        for (error, fault) in [
            (0.0, None),
            (drift, Some(Fault::Current)),
            (-drift, Some(Fault::Current)),
        ] {
            let mut bench = Bench::lit();
            bench.controller.set_modulation(30_000, millihertz).unwrap();
            bench.run(100);
            for turn in 0..100 {
                // Alternate signs: three bad readings in a row are needed, whatever their sign is.
                let side = if turn % 2 == 0 { ripple } else { -ripple };
                bench.extra_ua = error + side;
                bench.run(PERIOD);
            }
            assert_eq!(bench.fault(), fault, "{millihertz} mHz, error {error}");
        }
    }
}

/// Every fault that must cut the laser, and whether the TEC keeps running.
///
/// 40 ms are enough for the three bad readings that an analog fault needs. The third value of each
/// case tells whether the TEC may go on: yes when its own regulation is not in doubt.
#[test]
fn each_fault_cuts_the_laser() {
    /// What each case breaks.
    type Spoil = fn(&mut Bench);
    let cases: [(Spoil, Fault, bool); 9] = [
        (|b| b.thermistor_ok = false, Fault::Thermistor, false),
        (|b| b.armed = false, Fault::HardwareTrip, true),
        // Above 13.2 V the gate drivers of the TEC are in danger.
        (|b| b.input_mv = 13_600.0, Fault::InputSupply, false),
        (|b| b.input_mv = 9_000.0, Fault::InputSupply, false),
        // SW1 moved to the next step while the laser is on.
        (|b| b.laser_supply_mv = 4_700.0, Fault::LaserSupply, true),
        // Too much, then too little: a leak to ground also shows a wrong current.
        (|b| b.extra_ua = 30_000.0, Fault::Current, true),
        (|b| b.extra_ua = -50_000.0, Fault::Current, true),
        (|b| b.laser_c = 60.0, Fault::Temperature, false),
        (
            |b| b.controller.set_key(Err(KeyError::Missing)),
            Fault::KeyLost,
            false,
        ),
    ];
    for (spoil, fault, tec_stays) in cases {
        let mut bench = Bench::lit();
        spoil(&mut bench);
        bench.run(40);
        assert_eq!(bench.fault(), Some(fault));
        assert!(
            bench.out.laser_inhibit && !bench.out.laser_relays && bench.out.laser_code == 0,
            "{fault:?}"
        );
        assert_eq!(bench.out.tec_on, tec_stays, "{fault:?}");
    }
}

/// A laser that stops for a disturbance of 20 ms loses an hour of measurements for nothing.
#[test]
fn one_bad_reading_is_not_a_fault() {
    let mut bench = Bench::lit();
    bench.laser_supply_mv = 9_000.0;
    bench.run(20);
    bench.laser_supply_mv = 3_700.0;
    bench.run(100);
    assert_eq!(bench.fault(), None);
}

/// The rule that protects a person working on the light path: after an automatic stop only a new
/// order gives light, even if the cause has disappeared and the fault is cleared.
#[test]
fn never_starts_again_alone() {
    let mut bench = Bench::lit();
    // The latch is healthy again after 20 ms, but the fault is not cleared: the order must be
    // refused, and the host must learn that the reason is an old fault and not a present one.
    // The second half does the same with the fault cleared, but without any order.
    bench.armed = false;
    bench.run(20);
    bench.armed = true;
    bench.run(5_000);
    assert_eq!(
        bench.controller.laser_on(50_000, bench.now),
        Err(Refusal::Faulted)
    );
    // Clearing is an order of the host. It must not be enough to give light.
    bench.controller.clear_fault();
    bench.run(5_000);
    assert_eq!(bench.controller.state().1, LaserState::Off);
    bench.controller.laser_on(50_000, bench.now).unwrap();
    bench.run(1_000);
    assert_eq!(bench.controller.state().1, LaserState::On);
}

/// The TEC stays: a laser is safer at its temperature, and the next start will be faster.
#[test]
fn a_silent_host_stops_the_laser_only() {
    let mut bench = Bench::lit();
    bench.host = false;
    bench.run(4_900);
    assert_eq!(bench.fault(), None);
    bench.run(200);
    assert_eq!(bench.fault(), Some(Fault::LinkLost));
    assert!(bench.out.tec_on);
}

/// A comparison of dates instead of durations would stop the laser that day, or never again.
#[test]
fn the_time_counter_may_wrap() {
    // It wraps after 49 days of measurements.
    let mut bench = Bench::lit();
    bench.controller.last_word = u32::MAX - 5;
    bench.controller.laser_since = u32::MAX - 5_000;
    bench.controller.last_step = u32::MAX - 5;
    bench.now = 4;
    bench.run(3_000);
    assert_eq!(bench.fault(), None);
}

/// One jumper wrong: the test at a tenth of the current sees it. Both wrong together cannot be
/// seen, see `scale::tests::both_jumpers_wrong_cannot_be_seen`.
#[test]
fn a_wrong_jumper_is_found_at_low_current() {
    for (set, read) in [(Range::High, Range::Low), (Range::Low, Range::High)] {
        let mut bench = Bench::new();
        (bench.set_jumper, bench.read_jumper) = (set, read);
        bench.controller.tec_on(25_000, 0).unwrap();
        bench.run(12_000);
        bench.controller.laser_on(100_000, bench.now).unwrap();
        // The laser must be stopped before the current becomes interesting, not only in the end.
        let mut highest = 0.0_f32;
        for _ in 0..100 {
            bench.run(PERIOD);
            highest = highest.max(bench.current_ua());
        }
        assert_eq!(bench.fault(), Some(Fault::Current), "{set:?} {read:?}");
        assert!(highest < 45_000.0, "{highest}");
    }
}

/// The voltage is measured before the relays, so it is known while the laser is still isolated.
#[test]
fn a_supply_set_for_another_laser_is_refused_before_any_current() {
    let mut bench = Bench::new();
    bench.laser_supply_mv = 12_700.0;
    bench.controller.tec_on(25_000, 0).unwrap();
    bench.run(12_000);
    bench.controller.laser_on(100_000, bench.now).unwrap();
    for _ in 0..20 {
        bench.run(PERIOD);
        assert_eq!(bench.current_ua(), 0.0);
    }
    assert_eq!(bench.fault(), Some(Fault::LaserSupply));
}

/// The model of the laser is held at 28 degrees, as if its heat sink were missing.
#[test]
fn a_temperature_that_never_settles_is_a_fault() {
    let mut bench = Bench::new();
    bench.controller.tec_on(25_000, 0).unwrap();
    // 130 s, a little more than the longest time allowed.
    for _ in 0..13_000 {
        bench.run(PERIOD);
        // Three degrees away from the target, but still inside the limits of the key: only the
        // delay can find this fault.
        bench.laser_c = 28.0;
    }
    assert_eq!(bench.fault(), Some(Fault::Temperature));
    assert!(!bench.out.tec_on);
}

/// The laser is far outside its limits: the search reaches the end of its range and must stop.
#[test]
fn a_sensor_that_is_never_found_is_a_fault() {
    let mut bench = Bench::new();
    bench.controller.tec_on(25_000, 0).unwrap();
    for _ in 0..400 {
        bench.laser_c = 58.0;
        bench.run(PERIOD);
    }
    assert_eq!(bench.fault(), Some(Fault::Thermistor));
}

/// Two failures are accepted, the third one stops: without measurements no check is possible.
#[test]
fn silent_converters_stop_everything() {
    let mut bench = Bench::lit();
    assert!(!bench.controller.step_blind().laser_inhibit);
    bench.controller.step_blind();
    assert_eq!(bench.controller.step_blind(), Outputs::SAFE);
    assert_eq!(bench.fault(), Some(Fault::Converters));
    // Nothing is powered: the fault can wait until something is asked.
    assert_eq!(Controller::default().step_blind(), Outputs::SAFE);
}

// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Power and temperatures of the gas cell. The regulation is in `laser_driver_core::cell`.
//!
//! CMD_CELL carries the power and CELL_HEAT selects the element: low for the Peltier, high for the
//! resistor. With one wire for the selection, the board cannot feed both at the same time.
//!
//! The two thermistors use the converter of the processor, less precise than the ADS1115 but
//! sufficient for a cell regulated within a tenth of a degree.
//!
//! Their dividers have the same resistor values as the one of the laser, hence the same functions
//! for the conversion.

use core::cell::RefCell;
use core::sync::atomic::{AtomicU32, Ordering};

use embassy_rp::adc::{self, Adc, Channel};
use embassy_rp::gpio::{Level, Output, Pull};
use embassy_rp::peripherals::{ADC, PIN_26, PIN_27, PIN_28, PIN_29, PWM_SLICE6};
use embassy_rp::pwm::{self, Pwm};
use embassy_rp::{Peri, bind_interrupts};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::ThreadModeRawMutex;
use embassy_time::{Duration, Ticker, Timer};
use laser_driver_core::cell::{Cell, Drive};
use laser_driver_core::settings::CellSensors;

bind_interrupts!(struct Irqs {
    ADC_IRQ_FIFO => adc::InterruptHandler;
});

/// 120 MHz / 1200 = 100 kHz, the frequency for which the filter of the Peltier was computed.
const PERIOD: u16 = 1_200;
/// Period of the regulation.
const STEP_MS: u32 = 100;

/// Regulation, shared with the control task that receives the orders. It exists after the start
/// of [`run`]; both tasks belong to the same executor, so the lock never waits.
static CELL: Mutex<ThreadModeRawMutex, RefCell<Option<Cell>>> = Mutex::new(RefCell::new(None));

/// Number of steps done. The control task stops feeding the watchdog when it no longer moves.
pub static STEPS: AtomicU32 = AtomicU32::new(0);

/// Uses the regulation, if it is started.
pub fn with<R>(f: impl FnOnce(&mut Cell) -> R) -> Option<R> {
    CELL.lock(|cell| cell.borrow_mut().as_mut().map(f))
}

/// Average of 16 readings, as a fraction of the supply that also feeds the thermistor.
async fn ratio(adc: &mut Adc<'static, adc::Async>, input: &mut Channel<'static>) -> f32 {
    let mut sum = 0;
    for _ in 0..16 {
        // A failed reading counts as zero: the regulation then sees a short circuit and stops.
        sum += u32::from(adc.read(input).await.unwrap_or(0));
    }
    // The converter and the thermistor share the same supply, so its exact value does not matter.
    sum as f32 / (16.0 * 4_096.0)
}

/// Regulates the cell for ever. `sensors` are the thermistors that the board remembers; without
/// them the task runs all the same, because the watchdog waits for it, but gives no power.
#[embassy_executor::task]
pub async fn run(
    slice: Peri<'static, PWM_SLICE6>,
    power: Peri<'static, PIN_28>,
    heat: Peri<'static, PIN_29>,
    adc: Peri<'static, ADC>,
    cell: Peri<'static, PIN_26>,
    sink: Peri<'static, PIN_27>,
    sensors: Option<CellSensors>,
) {
    // Both outputs start at zero, like the pull-down resistors of the board before the program
    // runs.
    let mut config = pwm::Config::default();
    config.top = PERIOD - 1;
    let mut power = Pwm::new_output_a(slice, power, config.clone());
    let mut heat = Output::new(heat, Level::Low);
    let mut adc = Adc::new(adc, Irqs, adc::Config::default());
    let mut cell = Channel::new_pin(cell, Pull::None);
    let mut sink = Channel::new_pin(sink, Pull::None);
    // From here on the orders of the host are accepted.
    CELL.lock(|c| c.replace(Some(Cell::new(sensors))));

    let mut ticker = Ticker::every(Duration::from_millis(STEP_MS.into()));
    loop {
        // Measured while the power is on: the wires of the thermistors carry no power current.
        let ratios = (
            ratio(&mut adc, &mut cell).await,
            ratio(&mut adc, &mut sink).await,
        );
        let drive = with(|c| c.step(ratios.0, ratios.1, STEP_MS)).unwrap_or(Drive::Off);
        let (duty, heating) = match drive {
            // The selection stays where it is: moving it at each rest would be useless.
            Drive::Off => (0, heat.is_set_high()),
            Drive::Cool(thousandths) => (
                (u32::from(thousandths) * u32::from(PERIOD) / 1_000) as u16,
                false,
            ),
            Drive::Heat(on) => (if on { PERIOD } else { 0 }, true),
        };
        if heating != heat.is_set_high() {
            // The selection only changes without power, once the coil is empty.
            config.compare_a = 0;
            power.set_config(&config);
            Timer::after_millis(10).await;
            heat.set_level(heating.into());
        }
        // At full power the comparison value is above the top of the counter: the output then
        // never goes low.
        config.compare_a = duty;
        power.set_config(&config);
        STEPS.fetch_add_relaxed();
        // A ticker and not a delay: the integral of the regulation needs a constant period.
        ticker.next().await;
    }
}

/// Addition for the Cortex-M0+, which has no atomic instruction for it.
///
/// A plain load and store is not atomic between two writers, hence the restricted use.
trait Count {
    /// Adds one. Correct because a single task writes the counter.
    fn fetch_add_relaxed(&self);
}

impl Count for AtomicU32 {
    fn fetch_add_relaxed(&self) {
        self.store(
            self.load(Ordering::Relaxed).wrapping_add(1),
            Ordering::Relaxed,
        );
    }
}

// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Commands, set-point converters and measuring converters of the laser and of its TEC.
//!
//! Nothing is decided here. This module only knows the order in which the pins must move and the
//! registers of the converters; when and why is the subject of `laser_driver_core::controller`.
//!
//! U331 (0x48) measures what is linked to the regulation: laser current, error of the temperature,
//! TEC current, 12 V. U332 (0x49) measures the voltages around the laser and the 5 V.
//!
//! U451 (0x4A) converts the microphones. It shares this bus for its settings only; its sound is the
//! subject of `audio`. It has no part in the safety: without it the laser works all the same.
//!
//! The set-points go through SPI and never wait. The measurements go through I2C and give their
//! waiting time to the other tasks, about 13 ms per round.
//!
//! The conversion from codes to units is in `laser_driver_core::scale`.

use embassy_rp::gpio::{Input, Output};
use embassy_rp::i2c::{self, I2c};
use embassy_rp::peripherals::{I2C0, PIN_12, PIN_13};
use embassy_rp::spi::{self, ClkPin, MosiPin, Spi};
use embassy_rp::{Peri, bind_interrupts};
use embassy_time::{Duration, Timer, with_timeout};
use laser_driver_core::controller::{Inputs, Outputs};
use laser_driver_core::microphones::{self, Check};
use laser_driver_core::protocol::MicrophoneState;

bind_interrupts!(struct Irqs {
    I2C0_IRQ => i2c::InterruptHandler<I2C0>;
});

/// Commands, buffered by U305. Their rest state, without the processor, is everything off.
pub struct Commands {
    /// LASER_OFF: high closes the transistor of the current source.
    pub laser_off: Output<'static>,
    /// ON/OFF_LAS: relays, clear of the laser DAC and of the hardware latch.
    pub laser_relays: Output<'static>,
    /// ON/OFF_TEC: relay of the TEC and clear of its DAC.
    pub tec: Output<'static>,
    /// ON/OFF_REG: only kept to hold the pin low.
    pub _supply_off: Output<'static>,
}

/// Digital signals read back from the board.
pub struct Senses {
    /// FAULT_TEC: high while the thermistor of the laser is plausible.
    pub thermistor_ok: Input<'static>,
    /// H/C_TEC: high while the TEC heats.
    pub tec_heats: Input<'static>,
    /// LAS_ARMED after its divider: low once the hardware protection has tripped.
    pub armed: Input<'static>,
}

/// Bus of one set-point DAC.
type DacBus<T> = Spi<'static, T, spi::Blocking>;

/// Opens the bus of a set-point DAC. They only receive.
///
/// Blocking on purpose: 16 bits last 2 microseconds, less than the start of a DMA transfer.
pub fn dac<T: spi::Instance>(
    bus: Peri<'static, T>,
    clock: Peri<'static, impl ClkPin<T>>,
    data: Peri<'static, impl MosiPin<T>>,
) -> DacBus<T> {
    let mut config = spi::Config::default();
    // The DAC accepts 50 MHz. Slower edges go through less crosstalk to the analog part.
    config.frequency = 8_000_000;
    Spi::new_blocking_txonly(bus, clock, data, config)
}

/// One LTC2641 and the last code it received.
pub struct Dac<T: spi::Instance + 'static> {
    /// Clock and data. Not shared with the other DAC: the laser and the TEC keep separate tracks.
    bus: DacBus<T>,
    /// Selection, active low. Driven by hand because its rise is what updates the output.
    select: Output<'static>,
    /// `None` when the content of the DAC is unknown.
    last: Option<u16>,
}

impl<T: spi::Instance + 'static> Dac<T> {
    /// DAC on its own bus.
    pub fn new(bus: DacBus<T>, select: Output<'static>) -> Self {
        Self {
            bus,
            select,
            last: None,
        }
    }

    /// The enable signal has just cleared the DAC: whatever it held is lost.
    fn forget(&mut self) {
        self.last = None;
    }

    /// Writes a new code. An unchanged one is not sent: a write every 10 ms would be a 100 Hz
    /// noise on the laser, in the band where the gas is measured.
    fn set(&mut self, code: u16) {
        if self.last == Some(code) {
            return;
        }
        self.select.set_low();
        let sent = self
            .bus
            .blocking_write(&code.to_be_bytes())
            .and_then(|()| self.bus.flush());
        // The rising edge gives the code to the output.
        self.select.set_high();
        // After an error the content is unknown, and the next step writes again.
        self.last = sent.is_ok().then_some(code);
    }
}

/// Bus of the two measuring converters.
type AdcBus = I2c<'static, I2C0, i2c::Async>;

/// Opens the bus of the measuring converters, at the 400 kHz allowed by its 2.2k resistors.
pub fn i2c(
    bus: Peri<'static, I2C0>,
    scl: Peri<'static, PIN_13>,
    sda: Peri<'static, PIN_12>,
) -> AdcBus {
    let mut config = i2c::Config::default();
    // Fast mode: a round takes 13 ms, of which 10 ms are the conversions themselves.
    config.frequency = 400_000;
    I2c::new_async(bus, scl, sda, Irqs, config)
}

/// Addresses of U331 and U332.
const ADCS: [u16; 2] = [0x48, 0x49];
/// Conversion at 475 samples per second, +10 % for its internal clock, plus its wake-up.
const CONVERSION: Duration = Duration::from_micros(2_500);
/// A complete round lasts about 13 ms. Beyond this delay the bus is stuck.
const ROUND_LIMIT: Duration = Duration::from_millis(40);

/// Settings of the microphones: 2 ms when all goes well. Short, because the laser is not watched
/// meanwhile.
const MICROPHONES_LIMIT: Duration = Duration::from_millis(5);

/// All codes of one round of measurements.
pub struct Measures {
    /// What the state machine needs.
    pub inputs: Inputs,
    /// Code of the 5 V rail.
    pub logic: i16,
    /// The TEC heats.
    pub tec_heats: bool,
}

/// Laser and TEC part of the board.
pub struct Board {
    /// All the outputs are private: [`Board::apply`] is the only way to change them.
    commands: Commands,
    laser_dac: Dac<embassy_rp::peripherals::SPI0>,
    tec_dac: Dac<embassy_rp::peripherals::SPI1>,
    adc: AdcBus,
    senses: Senses,
}

impl Board {
    /// Gathers the parts; the commands are already in their safe state.
    pub fn new(
        commands: Commands,
        laser_dac: Dac<embassy_rp::peripherals::SPI0>,
        tec_dac: Dac<embassy_rp::peripherals::SPI1>,
        adc: AdcBus,
        senses: Senses,
    ) -> Self {
        Self {
            commands,
            laser_dac,
            tec_dac,
            adc,
            senses,
        }
    }

    /// Applies the decisions of the state machine.
    ///
    /// The order matters: what stops the laser comes first, what lets it shine comes last.
    pub fn apply(&mut self, out: &Outputs) {
        if out.laser_inhibit {
            self.commands.laser_off.set_high();
        }
        if !out.laser_relays {
            self.commands.laser_relays.set_low();
        }
        if !out.tec_on {
            self.commands.tec.set_low();
        }
        // Each enable signal holds its DAC at zero, so the code goes after the rise. The buffer
        // of the commands is much slower than the processor: 2 microseconds let it follow.
        if out.tec_on && self.commands.tec.is_set_low() {
            self.commands.tec.set_high();
            self.tec_dac.forget();
            cortex_m::asm::delay(240);
        }
        // While its enable signal is low the DAC ignores this and stays at zero, which is the code
        // asked in that case.
        self.tec_dac.set(out.tec_code);
        // Same method for the laser. LASER_OFF is still high here, so the relays close without
        // current.
        if out.laser_relays && self.commands.laser_relays.is_set_low() {
            self.commands.laser_relays.set_high();
            self.laser_dac.forget();
            cortex_m::asm::delay(240);
        }
        self.laser_dac.set(out.laser_code);
        if !out.laser_inhibit {
            self.commands.laser_off.set_low();
        }
    }

    /// Measures the eight analog signals, two at a time, and reads the digital ones.
    ///
    /// Returns `None` when a converter does not answer.
    pub async fn measure(&mut self) -> Option<Measures> {
        // A chip that holds the bus low would block this task for ever, and only the watchdog
        // would end it. Here the laser is stopped with a clear reason instead.
        let round = with_timeout(ROUND_LIMIT, Self::convert(&mut self.adc)).await;
        let [first, second] = round.ok()?.ok()?;
        Some(Measures {
            inputs: Inputs {
                laser_current: first[0],
                delta_t: first[1],
                tec_current: first[2],
                supply_12v: first[3],
                laser_wires: [second[0], second[1]],
                laser_supply: second[2],
                thermistor_ok: self.senses.thermistor_ok.is_high(),
                armed: self.senses.armed.is_high(),
            },
            logic: second[3],
            tec_heats: self.senses.tec_heats.is_high(),
        })
    }

    /// Checks the converter of the microphones, and gives it its settings when it lacks them.
    ///
    /// To be called about once per second. The settings written by a call are only confirmed by the
    /// next one, which also leaves time to the gain to reach its value.
    pub async fn microphones(&mut self, gains_half_db: [i8; 2]) -> MicrophoneState {
        let exchange = Self::set_microphones(&mut self.adc, gains_half_db);
        match with_timeout(MICROPHONES_LIMIT, exchange).await {
            Ok(Ok(state)) => state,
            _ => MicrophoneState::Missing,
        }
    }

    /// The exchange itself, without any limit of time.
    async fn set_microphones(
        bus: &mut AdcBus,
        gains_half_db: [i8; 2],
    ) -> Result<MicrophoneState, i2c::Error> {
        // One by one: reading several registers at once needs a special address on this chip.
        let mut values = [0; microphones::CHECKED.len()];
        for (register, value) in microphones::CHECKED.into_iter().zip(&mut values) {
            bus.write_read_async(
                microphones::ADDRESS,
                [register],
                core::slice::from_mut(value),
            )
            .await?;
        }
        match microphones::check(values, gains_half_db) {
            Check::Configured(state) => Ok(state),
            Check::ToConfigure => {
                for order in microphones::setup(gains_half_db) {
                    bus.write_async(microphones::ADDRESS, order).await?;
                }
                Ok(MicrophoneState::Starting)
            }
        }
    }

    /// Starts both converters on the same input number, waits once, then reads both: half of the
    /// time of one input after the other.
    async fn convert(bus: &mut AdcBus) -> Result<[[i16; 4]; 2], i2c::Error> {
        let mut codes = [[0; 4]; 2];
        for input in 0..4_u8 {
            // Register 1: start, input against ground, +/-4.096 V, one conversion; then 475
            // samples per second, comparator off.
            let order = [1, 0x80 | (4 + input) << 4 | 0x03, 0xc3];
            for address in ADCS {
                bus.write_async(address, order).await?;
            }
            Timer::after(CONVERSION).await;
            for (address, codes) in ADCS.into_iter().zip(&mut codes) {
                let mut answer = [0; 2];
                bus.write_read_async(address, [0], &mut answer).await?;
                codes[usize::from(input)] = i16::from_be_bytes(answer);
            }
        }
        // The codes stay raw: their meaning depends on the laser key, unknown here.
        Ok(codes)
    }
}

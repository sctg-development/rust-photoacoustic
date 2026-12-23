// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Firmware of the digital laser / TEC driver: start of the program and list of its tasks.
//!
//! | Task | Priority | Role |
//! |---|---|---|
//! | [`audio`] | interrupt | modulation of the laser and recording of the microphones, a new block every 2.7 ms |
//! | [`sound`] | interrupt, lower | sound card of the USB port, a packet every millisecond |
//! | [`control`] | normal | measurements, state machine, laser key, orders of the host |
//! | [`cell`] | normal | temperature of the gas cell |
//! | [`links`] | normal | USB and UART |
//!
//! The control task is the only one that touches the laser and its TEC, so no order can arrive
//! between two steps of a start. It also feeds the watchdog: if it stops, the chip restarts and
//! the resistors of the board put every output in its safe state.
//!
//! This file is the only one that knows the numbers of the pins. They must match the table `GPIO`
//! of `hardware/laser-driver/work/sheet_processor.py`.

#![no_std]
#![no_main]
#![warn(missing_docs)]

mod audio;
mod board;
mod cell;
mod control;
mod key_memory;
mod links;
mod settings;
mod sound;

use embassy_executor::{InterruptExecutor, Spawner};
use embassy_rp::clocks::{ClockConfig, CoreVoltage, PllConfig};
use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_rp::interrupt;
use embassy_rp::interrupt::{InterruptExt, Priority};
use embassy_rp::peripherals::WATCHDOG;
use embassy_rp::watchdog::Watchdog;

/// Runs the modulation above everything else. Its output must be ready every 2.7 ms, while the
/// computation of a temperature takes milliseconds on a processor without floating point unit.
static AUDIO_EXECUTOR: InterruptExecutor = InterruptExecutor::new();

/// Software interrupt lent to [`AUDIO_EXECUTOR`]; no peripheral uses it.
#[interrupt]
unsafe fn SWI_IRQ_1() {
    // SAFETY: called from this interrupt only, after `start` has unmasked it.
    unsafe { AUDIO_EXECUTOR.on_interrupt() }
}

/// Runs the sound card, between the modulation and the normal tasks: a missed millisecond is a
/// packet that the computer does not get, and a normal task may compute for longer than that.
static SOUND_EXECUTOR: InterruptExecutor = InterruptExecutor::new();

/// Software interrupt lent to [`SOUND_EXECUTOR`]; no peripheral uses it.
#[interrupt]
unsafe fn SWI_IRQ_0() {
    // SAFETY: called from this interrupt only, after `start` has unmasked it.
    unsafe { SOUND_EXECUTOR.on_interrupt() }
}

/// Restarts the whole chip. Its pins float at once, and the board goes to its safe state.
fn restart() -> ! {
    // SAFETY: the program stops here, so nobody else uses the watchdog.
    Watchdog::new(unsafe { WATCHDOG::steal() }).trigger_reset();
    loop {
        cortex_m::asm::nop();
    }
}

/// A failed check of the program. Waiting for the watchdog would leave the laser on for a second.
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    restart()
}

/// Bad memory access, for instance a stack overflow detected thanks to flip-link.
#[cortex_m_rt::exception]
unsafe fn HardFault(_: &cortex_m_rt::ExceptionFrame) -> ! {
    restart()
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    // 12 MHz x 100 / 5 / 2 = 120 MHz, an exact multiple of the bit clock of the audio DAC. The
    // usual 125 MHz would need a fractional divider, hence jitter on the modulation.
    let pll = PllConfig {
        refdiv: 1,
        fbdiv: 100,
        post_div1: 5,
        post_div2: 2,
    };
    let clocks = ClockConfig::manual_pll(12_000_000, pll, CoreVoltage::V1_10);
    let p = embassy_rp::init(embassy_rp::config::Config::new(clocks));

    // The commands first, and LASER_OFF before the others.
    let laser_off = Output::new(p.PIN_19, Level::High);
    // Until here the resistors of the board have held these four lines in the same state.
    let commands = board::Commands {
        laser_off,
        laser_relays: Output::new(p.PIN_18, Level::Low),
        tec: Output::new(p.PIN_20, Level::Low),
        // Low keeps the laser supply on: it can then be checked before the relays close.
        _supply_off: Output::new(p.PIN_21, Level::Low),
    };

    let watchdog = Watchdog::new(p.WATCHDOG);
    // Read before the watchdog is used again, which would erase the reason.
    let after_watchdog = watchdog.reset_reason().is_some();

    // One owner for the whole memory chip: it holds the program, the settings and an identity.
    // Read before the modulation starts: the flash cannot run the program meanwhile.
    let mut settings = settings::Settings::new(p.FLASH);
    // Given to the USB as serial number: a computer with two boards can tell which is which, even
    // after they were plugged in the other order.
    let id = settings.board_id();
    // Nothing valid on a new board: the cell then stays off until the host gives its thermistors.
    // The laser does not need them and works all the same.
    let sensors = settings.load();

    // Below the drivers, which only run for microseconds, and above every normal task.
    interrupt::SWI_IRQ_1.set_priority(Priority::P2);
    let urgent = AUDIO_EXECUTOR.start(interrupt::SWI_IRQ_1);
    let dac = audio::Pins {
        data: p.PIN_16,
        bit_clock: p.PIN_14,
        word_clock: p.PIN_15,
        sync: p.PIN_8,
        sound: p.PIN_7,
        unmute: Output::new(p.PIN_17, Level::Low),
    };
    // `unwrap` on a spawn: each task exists once, so it can only fail at the first start of a
    // new program, on the desk of its author.
    let (blocks, packets) = sound::channel();
    urgent.spawn(audio::run(p.PIO0, p.DMA_CH0, p.DMA_CH1, p.DMA_CH2, dac, blocks).unwrap());

    let laser_dac = board::dac(p.SPI0, p.PIN_2, p.PIN_3);
    let tec_dac = board::dac(p.SPI1, p.PIN_10, p.PIN_11);
    let board = board::Board::new(
        commands,
        board::Dac::new(laser_dac, Output::new(p.PIN_5, Level::High)),
        board::Dac::new(tec_dac, Output::new(p.PIN_9, Level::High)),
        board::i2c(p.I2C0, p.PIN_13, p.PIN_12),
        board::Senses {
            // R4 and R73 already pull these two; a pull-up here would hide a cut track.
            thermistor_ok: Input::new(p.PIN_22, Pull::Down),
            tec_heats: Input::new(p.PIN_23, Pull::None),
            armed: Input::new(p.PIN_24, Pull::Down),
        },
    );
    let key = key_memory::KeyMemory::new(p.PIO1, p.PIN_4);
    let led = Output::new(p.PIN_25, Level::Low);
    // From here on the watchdog runs and the board accepts orders.
    spawner.spawn(control::run(board, key, settings, led, watchdog, after_watchdog).unwrap());

    spawner.spawn(
        cell::run(
            p.PWM_SLICE6,
            p.PIN_28,
            p.PIN_29,
            p.ADC,
            p.PIN_26,
            p.PIN_27,
            sensors,
        )
        .unwrap(),
    );
    spawner.spawn(links::uart(p.UART0, p.PIN_0, p.PIN_1).unwrap());
    let endpoint = links::start_usb(spawner, p.USB, Input::new(p.PIN_6, Pull::Down), id);
    // P3 is the lowest priority of an interrupt: the modulation still passes first.
    interrupt::SWI_IRQ_0.set_priority(Priority::P3);
    let sound = SOUND_EXECUTOR.start(interrupt::SWI_IRQ_0);
    sound.spawn(sound::run(endpoint, packets).unwrap());
}

// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Modulation of the laser: samples to the audio DAC (U333) and its synchronisation signal.
//!
//! Two state machines of the same PIO. The first one makes the I2S signals. The second one
//! gives one bit of MOD_SYNC at each period of the word clock, which it reads on the pin: the
//! phase between the light and MOD_SYNC then cannot drift, even if a block arrives late.
//!
//! This task must never wait for anything else than its two transfers. A lock held by a slower task
//! or a computation with floating point numbers would make a hole in the sine wave, which the
//! analyser cannot tell from a change of the gas.
//!
//! To check on a board with an oscilloscope: MOD_SYNC on one channel, I_READ_LAS on the other. The
//! edges must fall on the crossings of the mean value; correct a constant shift with `sync_shift`.
//! A shift that changes with time would be a fault of this task.

use core::cell::Cell;

use embassy_futures::join::join;
use embassy_rp::gpio::Output;
use embassy_rp::peripherals::{DMA_CH0, DMA_CH1, PIN_8, PIN_14, PIN_15, PIN_16, PIO0};
use embassy_rp::pio::{self, Config, Direction, FifoJoin, Pio, ShiftConfig, ShiftDirection};
use embassy_rp::pio_programs::i2s::{PioI2sOut, PioI2sOutProgram};
use embassy_rp::{Peri, bind_interrupts, dma};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use laser_driver_core::synth::{SAMPLE_RATE, Synth};

bind_interrupts!(struct Irqs {
    PIO0_IRQ_0 => pio::InterruptHandler<PIO0>;
    DMA_IRQ_0 => dma::InterruptHandler<DMA_CH0>, dma::InterruptHandler<DMA_CH1>;
});

/// Frames in a block: 2.7 ms. Longer blocks would delay the stop of the modulation.
const FRAMES: usize = 128;

/// Wanted modulation.
#[derive(Clone, Copy)]
pub struct Wave {
    /// Frequency in thousandths of a hertz.
    pub millihertz: u32,
    /// Shift of MOD_SYNC in thousandths of a turn.
    pub sync_shift: u16,
    /// Amplitude, Q31 of the full scale.
    pub amplitude: i32,
}

/// Written by the control task, read at each block. A critical section is needed because the
/// modulation runs in an interrupt, above the control task.
static WAVE: Mutex<CriticalSectionRawMutex, Cell<Wave>> = Mutex::new(Cell::new(Wave {
    millihertz: 1_000_000,
    sync_shift: 0,
    amplitude: 0,
}));

/// Changes the modulation from the next block on.
pub fn set(wave: Wave) {
    WAVE.lock(|cell| cell.set(wave));
}

/// Pins of the audio DAC.
pub struct Pins {
    /// Samples.
    pub data: Peri<'static, PIN_16>,
    /// Bit clock.
    pub bit_clock: Peri<'static, PIN_14>,
    /// Word clock: low for the left channel, the only one that is wired.
    pub word_clock: Peri<'static, PIN_15>,
    /// MOD_SYNC.
    pub sync: Peri<'static, PIN_8>,
    /// XSMT of the DAC: high lets the sound out.
    pub unmute: Output<'static>,
}

/// Generates the modulation for ever, silence included.
///
/// Two buffers: one is played while the other is computed. The state machines hold a few samples
/// more, which covers the 85 microseconds allowed between the end of a block and the next one.
#[embassy_executor::task]
pub async fn run(
    pio: Peri<'static, PIO0>,
    dma_a: Peri<'static, DMA_CH0>,
    dma_b: Peri<'static, DMA_CH1>,
    pins: Pins,
) {
    // Destructured, because each driver takes the ownership of its own pins.
    let Pins {
        data,
        bit_clock,
        word_clock,
        sync,
        mut unmute,
    } = pins;
    let Pio {
        mut common,
        sm0,
        mut sm1,
        ..
    } = Pio::new(pio, Irqs);

    // 32 bits per channel: the DAC makes its own clock from the bit clock, and needs 64 bits per
    // frame for that. SCK is grounded on the board.
    let program = PioI2sOutProgram::new(&mut common);
    let mut i2s = PioI2sOut::new(
        &mut common,
        sm0,
        dma_a,
        Irqs,
        data,
        bit_clock,
        word_clock,
        SAMPLE_RATE,
        32,
        &program,
    );

    // `wait gpio` uses the number of the pin, so the word clock needs no configuration here.
    let follower = ::pio::pio_asm!(
        ".wrap_target",
        "wait 1 gpio 15",
        "wait 0 gpio 15", // start of a frame
        "out pins, 1",
        ".wrap"
    );
    // The bit leaves one frame after its sample has been sent, which is exactly when the DAC takes
    // this sample in account. The delay of its filter is added by the generator.
    let follower = common.load_program(&follower.program);
    let sync = common.make_pio_pin(sync);
    let mut config = Config::default();
    config.use_program(&follower, &[]);
    config.set_out_pins(&[&sync]);
    // Highest bit first, 32 frames per word: the format given by `Synth::fill`.
    config.shift_out = ShiftConfig {
        threshold: 32,
        direction: ShiftDirection::Left,
        auto_fill: true,
    };
    config.fifo_join = FifoJoin::TxOnly;
    sm1.set_config(&config);
    sm1.set_pin_dirs(Direction::Out, &[&sync]);
    // First, so that it sees the very first edge of the word clock.
    sm1.set_enable(true);
    let mut sync_dma = dma::Channel::new(dma_b, Irqs);

    let mut synth = Synth::new();
    // The first block is silence, so the clocks of the DAC start before any sound.
    let mut playing = ([[0_u32; 2]; FRAMES], [0_u32; FRAMES / 32]);
    let mut next = playing;
    i2s.start();
    loop {
        let samples = i2s.write(playing.0.as_flattened());
        // Both transfers start here. The rest of the loop has 2.7 ms.
        let bits = sm1.tx().dma_push(&mut sync_dma, &playing.1, false);
        // Computed while the other block plays.
        let wave = WAVE.lock(Cell::get);
        synth.set_frequency(wave.millihertz, wave.sync_shift);
        synth.set_amplitude(wave.amplitude);
        // Muted when there is nothing to play: the noise of the DAC would reach the laser.
        unmute.set_level((!synth.silent()).into());
        synth.fill(&mut next.0, &mut next.1);
        join(samples, bits).await;
        core::mem::swap(&mut playing, &mut next);
    }
}

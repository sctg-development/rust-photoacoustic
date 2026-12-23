// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Modulation of the laser: samples to the audio DAC (U333), its synchronisation signal, and the
//! sound of the two microphones (U451) recorded with the same clocks.
//!
//! Three state machines of the same PIO. The first one makes the I2S signals. The second one
//! gives one bit of MOD_SYNC at each period of the word clock, which it reads on the pin: the
//! phase between the light and MOD_SYNC then cannot drift, even if a block arrives late.
//!
//! The third one reads the microphones, and with each sample the level of the pin MOD_SYNC itself.
//! Sound and reference are thus joined by the hardware, and no counter can shift one of them. It
//! only follows the clocks: when they stop, it stops too and nothing is lost.
//!
//! This task must never wait for anything else than its transfers. A lock held by a slower task
//! or a computation with floating point numbers would make a hole in the sine wave, which the
//! analyser cannot tell from a change of the gas.
//!
//! To check on a board with an oscilloscope: MOD_SYNC on one channel, I_READ_LAS on the other. The
//! edges must fall on the crossings of the mean value; correct a constant shift with `sync_shift`.
//! A shift that changes with time would be a fault of this task.

use core::cell::Cell;

use core::sync::atomic::{AtomicBool, Ordering};

use embassy_futures::join::join;
use embassy_rp::gpio::Output;
use embassy_rp::peripherals::{
    DMA_CH0, DMA_CH1, DMA_CH2, PIN_7, PIN_8, PIN_14, PIN_15, PIN_16, PIO0,
};
use embassy_rp::pio::{self, Config, Direction, FifoJoin, Pio, ShiftConfig, ShiftDirection};
use embassy_rp::pio_programs::i2s::{PioI2sOut, PioI2sOutProgram};
use embassy_rp::{Peri, bind_interrupts, dma};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use laser_driver_core::sound::{Assembler, BLOCK_FRAMES as FRAMES};
use laser_driver_core::synth::{SAMPLE_RATE, Synth};

use crate::sound;

bind_interrupts!(struct Irqs {
    PIO0_IRQ_0 => pio::InterruptHandler<PIO0>;
    DMA_IRQ_0 => dma::InterruptHandler<DMA_CH0>, dma::InterruptHandler<DMA_CH1>,
        dma::InterruptHandler<DMA_CH2>;
});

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

/// True while the converter of the microphones has its settings and its clocks.
static HEARING: AtomicBool = AtomicBool::new(false);

/// Tells whether the sound received is valid. Otherwise all the channels are silent, the reference
/// too, so that no program can measure with them.
pub fn set_hearing(valid: bool) {
    HEARING.store(valid, Ordering::Relaxed);
}

/// Pins of the audio DAC and of the converter of the microphones.
pub struct Pins {
    /// Samples.
    pub data: Peri<'static, PIN_16>,
    /// Bit clock.
    pub bit_clock: Peri<'static, PIN_14>,
    /// Word clock: low for the left channel, the only one that is wired.
    pub word_clock: Peri<'static, PIN_15>,
    /// MOD_SYNC. Its number follows the one of `sound`: one instruction reads both.
    pub sync: Peri<'static, PIN_8>,
    /// MIC_DATA, the two microphones in turn.
    pub sound: Peri<'static, PIN_7>,
    /// XSMT of the DAC: high lets the sound out.
    pub unmute: Output<'static>,
}

/// Generates the modulation and records the microphones for ever, silence included.
///
/// Two buffers: one is played while the other is computed. The state machines hold a few samples
/// more, which covers the 85 microseconds allowed between the end of a block and the next one.
///
/// The recording also has two buffers and the same 85 microseconds. Its blocks end about 80
/// microseconds after the ones of the modulation, because the samples to play wait in the state
/// machine and the received ones do not: hence the order of the operations in the loop.
#[embassy_executor::task]
pub async fn run(
    pio: Peri<'static, PIO0>,
    dma_a: Peri<'static, DMA_CH0>,
    dma_b: Peri<'static, DMA_CH1>,
    dma_c: Peri<'static, DMA_CH2>,
    pins: Pins,
    mut listener: sound::Blocks,
) {
    // Destructured, because each driver takes the ownership of its own pins.
    let Pins {
        data,
        bit_clock,
        word_clock,
        sync,
        sound,
        mut unmute,
    } = pins;
    let Pio {
        mut common,
        sm0,
        mut sm1,
        mut sm2,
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

    // I2S sends the highest bit one clock after the edge of the word clock, hence the clock that is
    // skipped. 24 bits are read, then MIC_DATA and MOD_SYNC together: MOD_SYNC only changes at the
    // start of a frame, so it is stable here. The remaining clocks are ignored.
    //
    // Both clocks move together at the start of a half. The pause of 3 cycles (25 ns) lets the bit
    // clock really go down before it is looked at.
    //
    // Each half waits for its own edge: after a loss of samples, for instance while the settings
    // are written in the flash, the left and right channels cannot stay exchanged.
    let recorder = ::pio::pio_asm!(
        ".wrap_target",
        "wait 0 gpio 15 [3]", // left: microphone A
        "wait 1 gpio 14",
        "set x, 23",
        "left:",
        "wait 0 gpio 14",
        "wait 1 gpio 14", // the converter changes its output on the other edge
        "in pins, 1",
        "jmp x-- left",
        "in pins, 2",
        "wait 1 gpio 15 [3]", // right: microphone B
        "wait 1 gpio 14",
        "set x, 23",
        "right:",
        "wait 0 gpio 14",
        "wait 1 gpio 14",
        "in pins, 1",
        "jmp x-- right",
        "in pins, 2",
        ".wrap"
    );
    let recorder = common.load_program(&recorder.program);
    let sound = common.make_pio_pin(sound);
    let mut config = Config::default();
    config.use_program(&recorder, &[]);
    config.set_in_pins(&[&sound, &sync]);
    // One word for each half: the format expected by `Assembler::fill`.
    config.shift_in = ShiftConfig {
        threshold: 26,
        direction: ShiftDirection::Left,
        auto_fill: true,
    };
    config.fifo_join = FifoJoin::RxOnly;
    sm2.set_config(&config);
    sm2.set_pin_dirs(Direction::In, &[&sound]);
    sm2.set_enable(true);
    let mut sound_dma = dma::Channel::new(dma_c, Irqs);
    let mut assembler = Assembler::default();
    // `filling` receives the present block, `heard` holds the last complete one.
    let mut buffers = [[[0_u32; 2]; FRAMES]; 2];
    let [mut filling, mut heard] = buffers.each_mut();

    let mut synth = Synth::new();
    // The first block is silence, so the clocks of the DAC start before any sound.
    let mut playing = ([[0_u32; 2]; FRAMES], [0_u32; FRAMES / 32]);
    let mut next = playing;
    // Before the clocks, so that the first frame is not lost.
    let mut recording = sm2
        .rx()
        .dma_pull(&mut sound_dma, filling.as_flattened_mut(), false);
    i2s.start();
    loop {
        let samples = i2s.write(playing.0.as_flattened());
        // Both transfers start here. The rest of the loop has 2.7 ms.
        let bits = sm1.tx().dma_push(&mut sync_dma, &playing.1, false);
        // The recorded block ends now. Its successor must start before any computation.
        recording.await;
        core::mem::swap(&mut filling, &mut heard);
        recording = sm2
            .rx()
            .dma_pull(&mut sound_dma, filling.as_flattened_mut(), false);
        // Computed while the other block plays.
        let wave = WAVE.lock(Cell::get);
        synth.set_frequency(wave.millihertz, wave.sync_shift);
        synth.set_amplitude(wave.amplitude);
        // Muted when there is nothing to play: the noise of the DAC would reach the laser.
        unmute.set_level((!synth.silent()).into());
        synth.fill(&mut next.0, &mut next.1);
        // Never waits: without a listener the block is thrown away.
        listener.give(|frames| {
            assembler.fill(heard, HEARING.load(Ordering::Relaxed), frames);
        });
        join(samples, bits).await;
        core::mem::swap(&mut playing, &mut next);
    }
}

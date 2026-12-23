// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Simulated analyser with the reference of the laser driver, to try the lock-in without hardware.
//!
//! The other simulators start each frame at a random phase and give the same noise to both
//! microphones, which the subtraction then removes. A lock-in tested on them would prove nothing.
//! Here:
//!
//! - the phase runs on from one frame to the next, as with a real converter;
//! - each microphone has its own noise, so the subtraction does not remove it;
//! - the third channel is the square wave in phase with the light (`MOD_SYNC`).
//!
//! The signal is exact and known: the amplitude read by the lock-in can be compared with the
//! configuration.

use super::{AudioFrame, RealTimeAudioSource, SharedAudioStream};
use crate::config::{PhotoacousticConfig, SimulatedSourceConfig};
use anyhow::{ensure, Result};
use async_trait::async_trait;
use log::{error, info};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use std::f64::consts::TAU;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

/// Level of the simulated reference: a logic signal behind an attenuator, far from saturation.
const REFERENCE_LEVEL: f32 = 0.2;

/// Generator of the frames, separate from the real-time source so that tests do not have to wait.
///
/// # Examples
///
/// ```
/// use rust_photoacoustic::acquisition::SynchronousSimulator;
/// use rust_photoacoustic::config::{PhotoacousticConfig, SimulatedSourceConfig};
///
/// let mut simulator = SynchronousSimulator::new(
///     &PhotoacousticConfig::default(),
///     &SimulatedSourceConfig::default(),
///     42,
/// )
/// .unwrap();
/// let frame = simulator.next_frame();
/// assert_eq!(frame.extra_channels.len(), 1);
/// assert!(frame.is_valid());
/// ```
pub struct SynchronousSimulator {
    sample_rate: u32,
    frame_size: usize,
    /// Turns of the modulation per sample
    step: f64,
    /// Position in the period of the light, from 0 to 1, at the next sample
    turn: f64,
    amplitude: f64,
    /// Phase of microphone B on microphone A, in turns
    opposition: f64,
    noise: f64,
    random: StdRng,
    frame_number: u64,
}

impl SynchronousSimulator {
    /// Prepares the generator.
    ///
    /// # Arguments
    ///
    /// * `config` - `frequency` is the modulation of the light; `sample_rate` and `frame_size` are
    ///   those of the frames
    /// * `simulation` - `signal_amplitude` is the amplitude in each microphone,
    ///   `background_noise_amplitude` the RMS noise of each of them (Gaussian, independent), and
    ///   `phase_opposition_degrees` the phase between them. The other settings are not used
    /// * `seed` - the same seed gives the same noise
    ///
    /// # Errors
    ///
    /// When the frequency cannot be represented at this sample rate.
    pub fn new(
        config: &PhotoacousticConfig,
        simulation: &SimulatedSourceConfig,
        seed: u64,
    ) -> Result<Self> {
        let step = f64::from(config.frequency) / f64::from(config.sample_rate);
        ensure!(
            step > 0.0 && step < 0.5,
            "Simulated source: {} Hz cannot be sampled at {} Hz",
            config.frequency,
            config.sample_rate
        );
        Ok(Self {
            sample_rate: u32::from(config.sample_rate),
            frame_size: usize::from(config.frame_size),
            step,
            turn: 0.0,
            amplitude: f64::from(simulation.signal_amplitude),
            opposition: f64::from(simulation.phase_opposition_degrees) / 360.0,
            noise: f64::from(simulation.background_noise_amplitude),
            random: StdRng::seed_from_u64(seed),
            frame_number: 0,
        })
    }

    /// Makes the next frame: microphone A, microphone B, reference.
    ///
    /// The samples are cut at full scale, as a converter does.
    pub fn next_frame(&mut self) -> AudioFrame {
        let mut channels = [(); 3].map(|()| Vec::with_capacity(self.frame_size));
        for _ in 0..self.frame_size {
            let noise = self.gaussian_pair();
            for (channel, (offset, noise)) in [(0.0, noise.0), (self.opposition, noise.1)]
                .into_iter()
                .enumerate()
            {
                let x = self.amplitude * (TAU * (self.turn + offset)).sin() + self.noise * noise;
                channels[channel].push(x.clamp(-1.0, 1.0) as f32);
            }
            channels[2].push(if self.turn < 0.5 {
                REFERENCE_LEVEL
            } else {
                0.0
            });
            // Kept below one turn: precision would otherwise be lost after hours of simulation.
            self.turn = (self.turn + self.step).fract();
        }
        self.frame_number += 1;
        AudioFrame::from_channels(channels.into(), self.sample_rate, self.frame_number)
    }

    /// Two independent Gaussian numbers of variance 1 (Box-Muller method).
    fn gaussian_pair(&mut self) -> (f64, f64) {
        // From ]0, 1]: the logarithm of zero is infinite.
        let u: f64 = 1.0 - self.random.random::<f64>();
        let angle = TAU * self.random.random::<f64>();
        let radius = (-2.0 * u.ln()).sqrt();
        (radius * angle.cos(), radius * angle.sin())
    }
}

/// Real-time source made of a [`SynchronousSimulator`]: `source_type: "synchronous"`.
pub struct SynchronousSource {
    config: PhotoacousticConfig,
    simulation: SimulatedSourceConfig,
    streaming: Arc<AtomicBool>,
    handle: Option<tokio::task::JoinHandle<()>>,
}

impl SynchronousSource {
    /// Prepares the source; see [`SynchronousSimulator::new`] for the settings and the errors.
    pub fn new(config: PhotoacousticConfig, simulation: SimulatedSourceConfig) -> Result<Self> {
        // Built once for its checks: an error must stop the start of the program, not a task.
        SynchronousSimulator::new(&config, &simulation, 0)?;
        info!(
            "Synchronous simulated source: {} Hz, amplitude {}, noise {} rms",
            config.frequency, simulation.signal_amplitude, simulation.background_noise_amplitude
        );
        Ok(Self {
            config,
            simulation,
            streaming: Arc::new(AtomicBool::new(false)),
            handle: None,
        })
    }
}

#[async_trait]
impl RealTimeAudioSource for SynchronousSource {
    async fn start_streaming(&mut self, stream: Arc<SharedAudioStream>) -> Result<()> {
        if self.streaming.swap(true, Ordering::Relaxed) {
            return Ok(());
        }
        let mut simulator =
            SynchronousSimulator::new(&self.config, &self.simulation, rand::random())?;
        let period = Duration::from_secs_f64(
            f64::from(self.config.frame_size) / f64::from(self.config.sample_rate),
        );
        let streaming = Arc::clone(&self.streaming);
        self.handle = Some(tokio::spawn(async move {
            // An interval catches up its delays, so the mean rate is that of a real converter.
            let mut clock = tokio::time::interval(period);
            while streaming.load(Ordering::Relaxed) {
                clock.tick().await;
                if let Err(e) = stream.publish(simulator.next_frame()).await {
                    error!("Failed to publish a simulated frame: {e}");
                    break;
                }
            }
        }));
        Ok(())
    }

    async fn stop_streaming(&mut self) -> Result<()> {
        self.streaming.store(false, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
        Ok(())
    }

    fn is_streaming(&self) -> bool {
        self.streaming.load(Ordering::Relaxed)
    }

    fn sample_rate(&self) -> u32 {
        u32::from(self.config.sample_rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simulator(amplitude: f32, noise: f32) -> SynchronousSimulator {
        let config = PhotoacousticConfig {
            frequency: 2012.7,
            sample_rate: 48_000,
            ..PhotoacousticConfig::default()
        };
        let simulation = SimulatedSourceConfig {
            signal_amplitude: amplitude,
            background_noise_amplitude: noise,
            ..SimulatedSourceConfig::default()
        };
        SynchronousSimulator::new(&config, &simulation, 1).unwrap()
    }

    /// A jump of phase between two frames is the fault of the other simulators.
    #[test]
    fn the_phase_runs_on_between_frames() {
        let mut simulator = simulator(0.5, 0.0);
        let mut samples = simulator.next_frame().channel_a;
        samples.extend(simulator.next_frame().channel_a);
        for (n, x) in samples.iter().enumerate() {
            let expected = 0.5 * (TAU * 2012.7 * n as f64 / 48_000.0).sin();
            assert!((f64::from(*x) - expected).abs() < 1e-3, "sample {n}");
        }
    }

    /// The noise must have the level of the configuration and survive the subtraction.
    #[test]
    fn the_microphones_have_independent_noise() {
        let frame = simulator(0.0, 0.05).next_frame();
        let rms = |x: Vec<f32>| (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt();
        let difference = frame.channel_a.iter().zip(&frame.channel_b);
        let difference = rms(difference.map(|(a, b)| a - b).collect());
        assert!((rms(frame.channel_a) - 0.05).abs() < 0.003);
        assert!((difference - 0.05 * 2_f32.sqrt()).abs() < 0.004);
    }

    #[test]
    fn an_impossible_frequency_is_refused() {
        let config = PhotoacousticConfig {
            frequency: 30_000.0,
            ..PhotoacousticConfig::default()
        };
        assert!(SynchronousSource::new(config, SimulatedSourceConfig::default()).is_err());
    }
}

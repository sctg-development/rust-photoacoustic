// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Mock audio source module
//!
//! This module provides a mock audio source that generates synthetic photoacoustic signals
//! using the NoiseGenerator for testing and simulation purposes.
//!
//! It lets the whole measurement chain run without a sound card, a laser or gas: development of the
//! web interface, demonstrations and tests. The signal is a tone at the modulation frequency with
//! white noise. It has no gas model, so the concentrations computed from it mean nothing.
//!
//! The same source has two faces: [`AudioSource`] is asked for each frame by its caller, whereas
//! [`RealTimeAudioSource`] publishes them by itself in a background task.

use super::AudioSource;
use crate::acquisition::{AudioFrame, RealTimeAudioSource, SharedAudioStream};
use crate::config::PhotoacousticConfig;
use crate::utility::noise_generator::NoiseGenerator;
use anyhow::Result;
use async_trait::async_trait;
use log::{debug, error, info};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

/// Mock audio source that generates synthetic photoacoustic signals with controlled correlation
///
/// All amplitudes are fractions of full scale (1.0 = limit of the converter).
pub struct MockSource {
    generator: NoiseGenerator,
    sample_rate: u32,
    frame_size: usize,
    config: PhotoacousticConfig,
    // Mock signal parameters. The tone lasts `pulse_width` seconds at the start of each period of
    // the modulation; with the default 40 ms, longer than a period, it is continuous.
    noise_amplitude: f32,
    pulse_width: f32,
    min_pulse_amplitude: f32,
    max_pulse_amplitude: f32,
    correlation: f32,
    // Timing control for real-time simulation. A sound card gives its frames at a fixed rate;
    // without a pause, this source would fill the memory and the processor.
    last_frame_time: Option<Instant>,
    frame_duration: Duration,
    real_time_mode: bool,
    // Real-time streaming support: the flag is shared with the background task, which reads it
    // before each frame.
    streaming: Arc<AtomicBool>,
    stream_handle: Option<tokio::task::JoinHandle<()>>,
}

#[async_trait]
impl RealTimeAudioSource for MockSource {
    /// Start the background task that publishes the frames. Does nothing if it already runs.
    ///
    /// The task works on a copy of the settings: `set_correlation` and the other setters have no
    /// effect until the next start. It always keeps the real-time pace, whatever
    /// `set_real_time_mode` says.
    ///
    /// If the stream refuses a frame the task ends, but [`is_streaming`](Self::is_streaming) stays
    /// true until [`stop_streaming`](Self::stop_streaming) is called.
    async fn start_streaming(&mut self, stream: Arc<SharedAudioStream>) -> Result<()> {
        if self.streaming.load(Ordering::Relaxed) {
            return Ok(());
        }

        self.streaming.store(true, Ordering::Relaxed);

        let frame_size = self.frame_size;
        let sample_rate = self.sample_rate;
        let frame_duration = self.frame_duration;
        let streaming = self.streaming.clone();

        // Clone parameters for the async task
        let noise_amplitude = self.noise_amplitude;
        let frequency = self.config.frequency;
        let pulse_width = self.pulse_width;
        let min_pulse_amplitude = self.min_pulse_amplitude;
        let max_pulse_amplitude = self.max_pulse_amplitude;
        let correlation = self.correlation;

        let handle = tokio::spawn(async move {
            let mut generator = NoiseGenerator::new_from_system_time();
            let mut frame_number = 0u64;
            let mut last_frame_time = Instant::now();

            while streaming.load(Ordering::Relaxed) {
                // Real-time timing simulation
                let now = Instant::now();
                let elapsed = now.duration_since(last_frame_time);
                if elapsed < frame_duration {
                    let sleep_duration = frame_duration - elapsed;
                    tokio::time::sleep(sleep_duration).await;
                }
                last_frame_time = Instant::now();

                // Generate correlated stereo mock photoacoustic signal
                let samples = generator.generate_mock_photoacoustic_correlated(
                    frame_size as u32,
                    sample_rate,
                    noise_amplitude,
                    frequency,
                    pulse_width,
                    min_pulse_amplitude,
                    max_pulse_amplitude,
                    correlation,
                );

                // Convert interleaved i16 samples to separate f32 channels
                let mut channel_a = Vec::with_capacity(frame_size);
                let mut channel_b = Vec::with_capacity(frame_size);

                // The two sides are divided by different values because an i16 goes from -32768 to
                // 32767: the result then covers exactly -1.0 to 1.0.
                fn i16_to_f32(sample: i16) -> f32 {
                    if sample >= 0 {
                        sample as f32 / i16::MAX as f32
                    } else {
                        sample as f32 / -(i16::MIN as f32)
                    }
                }

                for chunk in samples.chunks_exact(2) {
                    let left = i16_to_f32(chunk[0]);
                    let right = i16_to_f32(chunk[1]);
                    channel_a.push(left);
                    channel_b.push(right);
                }

                frame_number += 1;
                let audio_frame = AudioFrame::new(channel_a, channel_b, sample_rate, frame_number);

                if let Err(e) = stream.publish(audio_frame).await {
                    error!("Failed to publish mock frame: {}", e);
                    break;
                }
            }
        });

        self.stream_handle = Some(handle);
        Ok(())
    }

    /// Stop the background task.
    ///
    /// The task is also aborted, because it may be asleep until its next frame.
    async fn stop_streaming(&mut self) -> Result<()> {
        self.streaming.store(false, Ordering::Relaxed);

        if let Some(handle) = self.stream_handle.take() {
            handle.abort();
        }

        Ok(())
    }

    fn is_streaming(&self) -> bool {
        self.streaming.load(Ordering::Relaxed)
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
}

impl MockSource {
    /// Create a new MockSource using the provided PhotoacousticConfig
    ///
    /// ### Arguments
    ///
    /// * `config` - PhotoacousticConfig containing frequency, sample_rate, and precision settings
    ///
    /// ### Returns
    ///
    /// A new MockSource instance configured for synthetic photoacoustic signal generation
    ///
    /// ### Examples
    ///
    /// ```
    /// use rust_photoacoustic::acquisition::MockSource;
    /// use rust_photoacoustic::config::PhotoacousticConfig;
    ///
    /// let config = PhotoacousticConfig::default();
    /// let mock_source = MockSource::new(config);
    /// ```
    pub fn new(config: PhotoacousticConfig) -> Result<Self> {
        let generator = NoiseGenerator::new_from_system_time();
        let sample_rate = config.sample_rate;
        let frame_size = config.frame_size as usize;

        let correlation = if let Some(ref simulated_config) = config.simulated_source {
            simulated_config.correlation.clamp(-1.0, 1.0)
        } else {
            // Older configurations have no such section: they keep the correlation they always had
            0.5
        };

        // Calculate frame duration for real-time simulation
        let frame_duration = Duration::from_secs_f64(frame_size as f64 / sample_rate as f64);

        info!("Creating MockSource with config:");
        info!("  Sample rate: {} Hz", sample_rate);
        info!("  Frequency: {} Hz", config.frequency);
        info!("  Precision: {} bits", config.precision);
        info!("  Frame size: {} samples per channel", frame_size);
        info!(
            "  Frame duration: {:.1}ms",
            frame_duration.as_secs_f64() * 1000.0
        );
        info!("  Expected FPS: {:.1}", 1.0 / frame_duration.as_secs_f64());
        info!("  Correlation: {}", correlation);

        Ok(Self {
            generator,
            sample_rate,
            frame_size,
            config,
            // Default mock signal parameters - can be made configurable later
            // Noise and pulses add up: stronger ones clip, and the peak finder then refuses the
            // signal as it does with a saturated microphone.
            noise_amplitude: 0.15,    // 15% noise level
            pulse_width: 0.04,        // 40ms pulse width
            min_pulse_amplitude: 0.4, // Minimum 40% pulse amplitude
            max_pulse_amplitude: 0.5, // Maximum 50% pulse amplitude
            correlation,
            last_frame_time: None,
            frame_duration,
            real_time_mode: true, // Enable real-time simulation by default
            streaming: Arc::new(AtomicBool::new(false)),
            stream_handle: None,
        })
    }

    /// Create a new MockSource with custom signal parameters
    ///
    /// ### Arguments
    ///
    /// * `config` - PhotoacousticConfig containing frequency, sample_rate, and precision settings
    /// * `correlation` - Correlation coefficient between channels [-1.0, 1.0]
    /// * `noise_amplitude` - Background noise amplitude [0.0, 1.0]
    /// * `pulse_width` - Width of each pulse in seconds
    /// * `min_pulse_amplitude` - Minimum pulse amplitude [0.0, 1.0]
    /// * `max_pulse_amplitude` - Maximum pulse amplitude [0.0, 1.0]
    pub fn with_signal_params(
        config: PhotoacousticConfig,
        correlation: f32,
        noise_amplitude: f32,
        pulse_width: f32,
        min_pulse_amplitude: f32,
        max_pulse_amplitude: f32,
    ) -> Result<Self> {
        let mut config = config.clone();
        // Create a temporary SimulatedSourceConfig with the provided correlation
        let mut simulated_config = crate::config::SimulatedSourceConfig::default();
        simulated_config.correlation = correlation.clamp(-1.0, 1.0);
        config.simulated_source = Some(simulated_config);
        let mut mock_source = Self::new(config)?;
        mock_source.noise_amplitude = noise_amplitude;
        mock_source.pulse_width = pulse_width;
        mock_source.min_pulse_amplitude = min_pulse_amplitude;
        mock_source.max_pulse_amplitude = max_pulse_amplitude;
        Ok(mock_source)
    }

    /// Update the correlation coefficient between channels, limited to -1.0..1.0
    ///
    /// At 1.0 both microphones hear the same signal, and their difference is zero.
    pub fn set_correlation(&mut self, correlation: f32) {
        self.correlation = correlation.clamp(-1.0, 1.0);
    }

    /// Update the noise amplitude, limited to 0.0..1.0 (fraction of full scale)
    pub fn set_noise_amplitude(&mut self, amplitude: f32) {
        self.noise_amplitude = amplitude.clamp(0.0, 1.0);
    }

    /// Update the pulse width in seconds; a negative value becomes 0, which leaves the noise alone
    pub fn set_pulse_width(&mut self, width: f32) {
        self.pulse_width = width.max(0.0);
    }

    /// Enable or disable real-time simulation
    ///
    /// Disabled, `read_frame` answers at once: useful for tests, which must not wait for the
    /// duration of the sound.
    pub fn set_real_time_mode(&mut self, enabled: bool) {
        self.real_time_mode = enabled;
        if !enabled {
            self.last_frame_time = None;
        }
    }
}

impl AudioSource for MockSource {
    /// Generate the next frame, after waiting for its turn in real-time mode.
    ///
    /// The wait blocks the calling thread. Its duration is counted from the previous call, so the
    /// time spent by the caller is not added to it.
    fn read_frame(&mut self) -> Result<(Vec<f32>, Vec<f32>)> {
        // Real-time timing simulation
        if self.real_time_mode {
            let now = Instant::now();

            if let Some(last_time) = self.last_frame_time {
                let elapsed = now.duration_since(last_time);
                if elapsed < self.frame_duration {
                    let sleep_duration = self.frame_duration - elapsed;
                    // debug!(
                    //     "Mock timing: sleeping for {:.1}ms to maintain real-time generation",
                    //     sleep_duration.as_secs_f64() * 1000.0
                    // );
                    std::thread::sleep(sleep_duration);
                }
            }

            self.last_frame_time = Some(Instant::now());
        }

        // Generate correlated stereo mock photoacoustic signal
        let samples = self.generator.generate_mock_photoacoustic_correlated(
            self.frame_size as u32,
            self.sample_rate,
            self.noise_amplitude,
            self.config.frequency,
            self.pulse_width,
            self.min_pulse_amplitude,
            self.max_pulse_amplitude,
            self.correlation,
        );

        // Convert interleaved i16 samples to separate f32 channels
        let mut channel_a = Vec::with_capacity(self.frame_size);
        let mut channel_b = Vec::with_capacity(self.frame_size);

        fn i16_to_f32(sample: i16) -> f32 {
            if sample >= 0 {
                sample as f32 / i16::MAX as f32
            } else {
                sample as f32 / -(i16::MIN as f32)
            }
        }

        for chunk in samples.chunks_exact(2) {
            let left = i16_to_f32(chunk[0]);
            let right = i16_to_f32(chunk[1]);
            channel_a.push(left);
            channel_b.push(right);
        }

        Ok((channel_a, channel_b))
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PhotoacousticConfig;
    /// A complete configuration must be accepted.
    #[test]
    fn test_mock_source_creation() {
        let mut config = PhotoacousticConfig::default();
        config.frame_size = 1024;
        let mut simulated_config = crate::config::SimulatedSourceConfig::default();
        simulated_config.correlation = 0.7;
        config.simulated_source = Some(simulated_config);
        let mock_source = MockSource::new(config);
        assert!(mock_source.is_ok());
    }
    /// The frame must have the requested size, and never exceed full scale: a sample outside this
    /// range would be impossible with a real converter, and would hide an error of conversion.
    #[test]
    fn test_mock_source_read_frame() {
        let mut config = PhotoacousticConfig::default();
        config.frame_size = 512;
        let mut simulated_config = crate::config::SimulatedSourceConfig::default();
        simulated_config.correlation = 0.5;
        config.simulated_source = Some(simulated_config);
        let mut mock_source = MockSource::new(config).unwrap();

        let result = mock_source.read_frame();
        assert!(result.is_ok());

        let (channel_a, channel_b) = result.unwrap();
        assert_eq!(channel_a.len(), 512);
        assert_eq!(channel_b.len(), 512);

        // Check that samples are in valid range [-1.0, 1.0]
        for sample in &channel_a {
            assert!(sample >= &-1.0 && sample <= &1.0);
        }
        for sample in &channel_b {
            assert!(sample >= &-1.0 && sample <= &1.0);
        }
    }
    /// Values inside the limits must be stored without being changed.
    #[test]
    fn test_mock_source_parameter_updates() {
        let mut config = PhotoacousticConfig::default();
        config.frame_size = 1024;
        let mut simulated_config = crate::config::SimulatedSourceConfig::default();
        simulated_config.correlation = 0.7;
        config.simulated_source = Some(simulated_config);
        let mut mock_source = MockSource::new(config).unwrap();

        mock_source.set_correlation(0.9);
        assert_eq!(mock_source.correlation, 0.9);

        mock_source.set_noise_amplitude(0.5);
        assert_eq!(mock_source.noise_amplitude, 0.5);

        mock_source.set_pulse_width(0.02);
        assert_eq!(mock_source.pulse_width, 0.02);
    }
    /// Impossible values must be brought back to the nearest limit. A correlation above 1 would
    /// give the square root of a negative number in the generator, and thus samples without
    /// meaning.
    #[test]
    fn test_mock_source_parameter_clamping() {
        let mut config = PhotoacousticConfig::default();
        config.frame_size = 1024;
        let mut simulated_config = crate::config::SimulatedSourceConfig::default();
        simulated_config.correlation = 0.7;
        config.simulated_source = Some(simulated_config);
        let mut mock_source = MockSource::new(config).unwrap();

        // Test correlation clamping
        mock_source.set_correlation(2.0);
        assert_eq!(mock_source.correlation, 1.0);

        mock_source.set_correlation(-2.0);
        assert_eq!(mock_source.correlation, -1.0);

        // Test noise amplitude clamping
        mock_source.set_noise_amplitude(2.0);
        assert_eq!(mock_source.noise_amplitude, 1.0);

        mock_source.set_noise_amplitude(-0.5);
        assert_eq!(mock_source.noise_amplitude, 0.0);
    }
}

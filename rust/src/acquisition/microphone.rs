// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Microphones connected to a sound card, read with CPAL.
//!
//! Three actors share the work:
//!
//! 1. the callback of the driver converts the samples and sends them by chunks. It runs in the audio
//!    thread, where any wait loses samples;
//! 2. a thread keeps the CPAL stream alive, because this object cannot move between threads;
//! 3. `read_frame` or the task of `start_streaming` groups the chunks into frames.
//!
//! Every channel of the card is kept. The channels after the two microphones carry for example the
//! reference of the lock-in, which must come from the same card to share its clock.

use crate::acquisition::stream::split_channels;
use crate::acquisition::{AudioFrame, RealTimeAudioSource, SharedAudioStream};
use crate::config::PhotoacousticConfig;

use super::capture::{supervise, Chunk, ChunkSender, StreamHealth, Timing};
use super::AudioSource;
use anyhow::{Context, Result};
use async_trait::async_trait;
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    Device, FromSample, Host, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
    SupportedStreamConfig, SupportedStreamConfigRange, I24, U24,
};
use log::{debug, error, info, warn};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc::{Receiver, RecvTimeoutError},
    Arc, Mutex,
};
use std::time::Duration;

/// Longest delay between the sound card and the measurement, in seconds. Beyond it, samples are
/// lost: a value that is several minutes old is worse than a hole.
const MAX_DELAY_SECONDS: usize = 2;

/// Error types for microphone source
#[derive(thiserror::Error, Debug)]
pub enum MicrophoneError {
    /// The computer has no audio input, or the user has no right to open it
    #[error("No audio devices found")]
    NoDevicesFound,
    /// No input device has this text in its name; the log lists those that exist
    #[error("Device '{0}' not found")]
    DeviceNotFound(String),
    /// The device cannot record the channels at the rate asked for
    #[error("Failed to get device configuration: {0}")]
    ConfigurationError(String),
    /// The device gives samples that `create_stream` cannot convert
    #[error("Unsupported sample format: {0:?}")]
    UnsupportedFormat(SampleFormat),
    /// The driver stopped the stream
    #[error("Audio stream error: {0}")]
    StreamError(String),
}

/// Audio source that reads from a microphone device using CPAL
pub struct MicrophoneSource {
    device: Device,
    config: StreamConfig,
    sample_rate: u32,
    frame_size: usize,
    /// Rate really used by the device, which may differ from the configuration without
    /// `input_channels`: always compute the frequencies from this one
    /// Chunks from the audio thread, one vector per channel
    receiver: Arc<Mutex<Receiver<Chunk>>>,
    /// Chunks lost since the last time they were reported
    lost_chunks: Arc<AtomicU64>,
    /// The audio thread stops when this value is dropped
    _owner: Arc<()>,
    /// Samples received but not yet delivered, one vector per channel
    internal_buffer: Vec<Vec<f32>>,
    /// Samples per channel in a chunk of the audio thread
    target_chunk_size: usize,
    // Real-time streaming support
    streaming: Arc<AtomicBool>,
    stream_handle: Option<tokio::task::JoinHandle<()>>,
}

#[async_trait]
impl RealTimeAudioSource for MicrophoneSource {
    /// Publish the frames of the microphones on `stream`
    ///
    /// `read_frame` and this function empty the same queue: use only one of them for a source.
    ///
    /// A second call while the stream runs does nothing.
    async fn start_streaming(&mut self, stream: Arc<SharedAudioStream>) -> Result<()> {
        if self.streaming.load(Ordering::Relaxed) {
            return Ok(());
        }

        self.streaming.store(true, Ordering::Relaxed);
        let receiver = self.receiver.clone();
        let frame_size = self.frame_size;
        let sample_rate = self.sample_rate;
        let streaming = self.streaming.clone();
        let chunk_size = self.target_chunk_size as u64;
        let lost = self.lost_chunks.clone();

        // A blocking thread: waiting for the sound card would otherwise occupy one of the few
        // threads that also serve the web interface.
        let runtime = tokio::runtime::Handle::current();
        let handle = tokio::task::spawn_blocking(move || {
            let mut frame_number = 0u64;
            let mut internal_buffer: Vec<Vec<f32>> = Vec::new();

            while streaming.load(Ordering::Relaxed) {
                // The timeout lets the loop see that `streaming` became false when the device is
                // silent.
                let received = receiver
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_millis(100));
                let chunk = match received {
                    Ok(chunk) => chunk,
                    // No sample: the supervision of the card reports it and opens it again.
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => {
                        warn!("Microphone audio stream disconnected");
                        streaming.store(false, Ordering::Relaxed);
                        break;
                    }
                };

                if chunk.after_gap {
                    internal_buffer.clear();
                    // The missing number tells the subscribers that the signal is interrupted.
                    frame_number += 1;
                    let chunks = lost.swap(0, Ordering::Relaxed);
                    let frames = (chunks * chunk_size).div_ceil(frame_size as u64).max(1);
                    warn!("Microphone: about {frames} audio frames lost");
                    stream.count_dropped(frames);
                }
                append(&mut internal_buffer, chunk.channels);

                while internal_buffer[0].len() >= frame_size {
                    frame_number += 1;
                    let audio_frame = AudioFrame::from_channels(
                        take_frame(&mut internal_buffer, frame_size),
                        sample_rate,
                        frame_number,
                    );
                    if let Err(e) = runtime.block_on(stream.publish(audio_frame)) {
                        error!("Failed to publish microphone frame: {}", e);
                        break;
                    }
                }
            }
        });

        self.stream_handle = Some(handle);
        Ok(())
    }

    /// Stop publishing. The device stays open, so that a new start is immediate.
    async fn stop_streaming(&mut self) -> Result<()> {
        self.streaming.store(false, Ordering::Relaxed);

        // It ends by itself within 100 ms. Waiting for it leaves the queue free for a new start.
        if let Some(handle) = self.stream_handle.take() {
            handle.await.context("The microphone thread has failed")?;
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

impl MicrophoneSource {
    /// Open the device named in the configuration and start to record
    ///
    /// # Arguments
    ///
    /// * `config.input_device` - part of the name of the device, `first` for the first one, `None` for
    ///   the one chosen in the system
    /// * `config.input_channels` - minimum number of channels. `None` accepts the default of the
    ///   driver, whatever its rate
    ///
    /// # Errors
    ///
    /// When no device fits. A failure of the stream itself comes later, in the audio thread, which
    /// logs it and opens the device again.
    /// Create a new MicrophoneSource for the device specified in the configuration
    pub fn new(config: PhotoacousticConfig) -> Result<Self> {
        let mut config = config.clone();
        let host = cpal::default_host();

        // If the input_device is first use the first device found
        if config.input_device.is_some() && config.input_device.as_deref() == Some("first") {
            // Use the first available input device
            let devices: Vec<Device> = host
                .input_devices()
                .context("Failed to get input devices")?
                .collect();
            if devices.is_empty() {
                Self::list_available_devices(&host);
                return Err(MicrophoneError::NoDevicesFound.into());
            }
            info!("Using first available input device: {}", devices[0].name()?);
            config.input_device = Some(devices[0].name()?);
        }

        let device = Self::find_device(&host, config.input_device.as_deref())?;

        info!(
            "Selected audio device: {}",
            device.name().unwrap_or_else(|_| "Unknown".to_string())
        );
        let supported_config = match config.input_channels {
            // Many drivers open a multichannel device in stereo by default: the reference of the
            // lock-in would silently be missing.
            Some(channels) => choose_config(
                device
                    .supported_input_configs()
                    .context("Failed to list the input configurations")?,
                channels,
                u32::from(config.sample_rate),
            )?,
            None => device
                .default_input_config()
                .context("Failed to get default input configuration")?,
        };

        // Use the device's native configuration
        let stream_config: StreamConfig = supported_config.clone().into();
        if stream_config.channels < 2 {
            warn!(
                "The audio device has one channel only: the second microphone is replaced by \
                 silence, the noise of the room is not subtracted"
            );
        }
        let sample_rate = stream_config.sample_rate;
        let frame_size = config.frame_size as usize;

        info!(
            "Audio configuration: {} Hz, {} channels, format: {:?}",
            sample_rate,
            stream_config.channels,
            supported_config.sample_format()
        );
        info!(
            "Frame configuration: {} samples per channel, {:.1}ms duration, expected {:.1} FPS",
            frame_size,
            (frame_size as f64 / sample_rate as f64) * 1000.0,
            sample_rate as f64 / frame_size as f64
        );

        // Calculate optimal chunk size for smoother streaming
        // Use smaller chunks (about 20-50ms) instead of the full frame
        let target_chunk_size = (sample_rate as f32 * 0.02) as usize; // 20ms chunks
        let target_chunk_size = target_chunk_size.max(512).min(frame_size / 4); // Clamp between 512 and 1/4 frame

        let queue = (MAX_DELAY_SECONDS * sample_rate as usize).div_ceil(target_chunk_size);
        let (sender, receiver, lost_chunks) = ChunkSender::new(queue);

        let owner = Arc::new(());
        let owner_seen_by_thread = Arc::downgrade(&owner);
        let stream_config_clone = stream_config.clone();
        let sample_format = supported_config.sample_format();
        // The exact name: another card must not replace a missing one, its gain is not calibrated.
        let device_name = device.name().ok();
        let mut first_device = Some(device.clone());
        std::thread::spawn(move || {
            supervise(owner_seen_by_thread, Timing::default(), |health| {
                let device = match first_device.take() {
                    Some(device) => device,
                    None => {
                        // The old handle designates a card that has disappeared, even when the
                        // same one is plugged in again.
                        sender.mark_gap();
                        Self::find_device(&cpal::default_host(), device_name.as_deref())?
                    }
                };
                let stream = Self::create_stream(
                    &device,
                    &stream_config_clone,
                    sample_format,
                    sender.clone(),
                    target_chunk_size,
                    health,
                )?;
                stream.play()?;
                Ok(stream)
            });
        });
        Ok(Self {
            device,
            config: stream_config,
            sample_rate,
            frame_size,
            receiver: Arc::new(Mutex::new(receiver)),
            lost_chunks,
            _owner: owner,
            internal_buffer: Vec::new(),
            target_chunk_size,
            streaming: Arc::new(AtomicBool::new(false)),
            stream_handle: None,
        })
    }

    /// Find the device whose name contains `device_name`, or the default one
    ///
    /// A part of the name is enough because systems add a number to it, which changes with the USB port.
    /// Find the audio device to use
    fn find_device(host: &Host, device_name: Option<&str>) -> Result<Device> {
        let devices: Vec<Device> = host
            .input_devices()
            .context("Failed to get input devices")?
            .collect();

        if devices.is_empty() {
            Self::list_available_devices(host);
            return Err(MicrophoneError::NoDevicesFound.into());
        }

        let device = if let Some(name) = device_name {
            // Find device by name
            devices
                .into_iter()
                .find(|d| d.name().map(|n| n.contains(name)).unwrap_or(false))
                .ok_or_else(|| {
                    Self::list_available_devices(host);
                    MicrophoneError::DeviceNotFound(name.to_string())
                })?
        } else {
            // Use default device
            host.default_input_device().ok_or_else(|| {
                Self::list_available_devices(host);
                MicrophoneError::NoDevicesFound
            })?
        };

        Ok(device)
    }

    /// Write the names of the input devices in the log
    ///
    /// Called before an error only, so that the user can copy the right name in the configuration.
    /// List all available audio input devices
    fn list_available_devices(host: &Host) {
        error!("Available audio input devices:");
        if let Ok(devices) = host.input_devices() {
            for (i, device) in devices.enumerate() {
                let name = device.name().unwrap_or_else(|_| "Unknown".to_string());
                error!("  {}: {}", i, name);

                // Show device capabilities
                if let Ok(config) = device.default_input_config() {
                    error!("    - Sample rate: {} Hz", config.sample_rate());
                    error!("    - Channels: {}", config.channels());
                    error!("    - Format: {:?}", config.sample_format());
                }
            }
        } else {
            error!("  Failed to enumerate devices");
        }
    }
    /// Create the audio stream, whatever the sample format of the device
    ///
    /// # Arguments
    ///
    /// * `sender` - receives the chunks, one vector per channel
    /// * `chunk_size` - samples per channel in a chunk
    ///
    /// # Errors
    ///
    /// When the format is not PCM, or when the device refuses the configuration.
    fn create_stream(
        device: &Device,
        config: &StreamConfig,
        sample_format: SampleFormat,
        sender: ChunkSender,
        chunk_size: usize,
        health: Arc<StreamHealth>,
    ) -> Result<Stream> {
        match sample_format {
            SampleFormat::F32 => Self::open::<f32>(device, config, sender, chunk_size, health),
            SampleFormat::I16 => Self::open::<i16>(device, config, sender, chunk_size, health),
            SampleFormat::U16 => Self::open::<u16>(device, config, sender, chunk_size, health),
            // Multichannel converters give 24 bits, alone or in a word of 32 bits.
            SampleFormat::I24 => Self::open::<I24>(device, config, sender, chunk_size, health),
            SampleFormat::U24 => Self::open::<U24>(device, config, sender, chunk_size, health),
            SampleFormat::I32 => Self::open::<i32>(device, config, sender, chunk_size, health),
            _ => Err(MicrophoneError::UnsupportedFormat(sample_format).into()),
        }
    }

    /// Create the audio stream for samples of type `T`
    ///
    /// The callback runs in the audio thread: it only converts, groups and sends the samples.
    fn open<T>(
        device: &Device,
        config: &StreamConfig,
        sender: ChunkSender,
        chunk_size: usize,
        health: Arc<StreamHealth>,
    ) -> Result<Stream>
    where
        T: SizedSample,
        f32: FromSample<T>,
    {
        let channels = usize::from(config.channels).max(1);
        let samples_per_chunk = chunk_size * channels;
        let mut buffer = Vec::<f32>::with_capacity(2 * samples_per_chunk);
        let broken = Arc::clone(&health);
        let stream = device.build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                health.callbacks.fetch_add(1, Ordering::Relaxed);
                buffer.extend(data.iter().map(|x| f32::from_sample(*x)));
                while buffer.len() >= samples_per_chunk {
                    let chunk: Vec<f32> = buffer.drain(..samples_per_chunk).collect();
                    sender.send(split_channels(&chunk, channels));
                }
            },
            move |err| {
                error!("Audio stream error: {}", err);
                // The other errors, such as an overrun, do not end the stream.
                if matches!(
                    err,
                    cpal::StreamError::DeviceNotAvailable | cpal::StreamError::StreamInvalidated
                ) {
                    broken.broken.store(true, Ordering::Relaxed);
                }
            },
            None,
        )?;
        Ok(stream)
    }

    /// Get information about the selected device
    pub fn device_info(&self) -> String {
        format!(
            "Device: {}, Sample Rate: {} Hz, Channels: {}",
            self.device.name().unwrap_or_else(|_| "Unknown".to_string()),
            self.sample_rate,
            self.config.channels
        )
    }
}

impl AudioSource for MicrophoneSource {
    /// Wait for the next frame of both microphones
    ///
    /// The second microphone of a mono device is silent, see [`AudioFrame::from_channels`].
    ///
    /// # Errors
    ///
    /// When the audio thread has ended. An unplugged device gives no error: this call waits until it
    /// is plugged in again.
    fn read_frame(&mut self) -> Result<(Vec<f32>, Vec<f32>)> {
        // Pre-buffer strategy: collect some initial data to smooth streaming
        // One more frame than needed absorbs the irregular arrival of the chunks.
        let min_buffer_frames = 2; // Keep at least 2 frames worth of data buffered
        let target_buffer_size = self.frame_size * min_buffer_frames;

        // Keep collecting chunks until we have enough for smooth streaming
        while self.internal_buffer.first().map_or(0, Vec::len) < target_buffer_size {
            let chunk = {
                let receiver = self.receiver.lock().unwrap();
                receiver.recv().context("Audio stream has stopped")?
            };
            if chunk.after_gap {
                self.internal_buffer.clear();
            }
            append(&mut self.internal_buffer, chunk.channels);
        }

        // This interface has two channels only: the others are not used here.
        let mut channels = take_frame(&mut self.internal_buffer, self.frame_size).into_iter();
        let frame_a = channels.next().unwrap_or_default();
        let frame_b = channels.next().unwrap_or_else(|| vec![0.0; frame_a.len()]);

        Ok((frame_a, frame_b))
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
}

/// Add a chunk at the end of the buffer of each channel
fn append(buffer: &mut Vec<Vec<f32>>, chunk: Vec<Vec<f32>>) {
    // Empty before the first chunk: only the stream knows the number of channels.
    buffer.resize_with(chunk.len(), Vec::new);
    for (kept, new) in buffer.iter_mut().zip(chunk) {
        kept.extend(new);
    }
}

/// Take the oldest `size` samples of each channel
///
/// The channels always advance together: a shift of one sample would turn the phase of the lock-in.
fn take_frame(buffer: &mut [Vec<f32>], size: usize) -> Vec<Vec<f32>> {
    buffer
        .iter_mut()
        .map(|channel| channel.drain(..size.min(channel.len())).collect())
        .collect()
}

/// Choose how to open a device when the number of channels matters
///
/// # Arguments
///
/// * `ranges` - what the device can do
/// * `channels` - number of channels needed; a device with more is accepted
/// * `sample_rate` - samples per second, exactly
///
/// # Returns
///
/// The configuration with the fewest channels, then with the best resolution.
///
/// # Errors
///
/// When the device cannot do it. Opening it with fewer channels would lose the reference.
fn choose_config(
    ranges: impl Iterator<Item = SupportedStreamConfigRange>,
    channels: u16,
    sample_rate: u32,
) -> Result<SupportedStreamConfig> {
    // 24 bits in the mantissa of an f32: the wider formats bring nothing more.
    let resolution = |format: SampleFormat| match format {
        SampleFormat::I24 | SampleFormat::U24 | SampleFormat::I32 | SampleFormat::F32 => 24,
        SampleFormat::I16 | SampleFormat::U16 => 16,
        _ => 0, // Not readable by `create_stream`
    };
    ranges
        .filter(|r| r.channels() >= channels && resolution(r.sample_format()) > 0)
        .filter_map(|r| r.try_with_sample_rate(sample_rate))
        .min_by_key(|c| (c.channels(), -resolution(c.sample_format())))
        .ok_or_else(|| {
            MicrophoneError::ConfigurationError(format!(
                "the device cannot record {channels} channels at {sample_rate} Hz"
            ))
            .into()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpal::SupportedBufferSize;

    /// The fewest channels that are enough, the best format, and never a silent replacement.
    #[test]
    fn the_configuration_has_the_channels_asked_for() {
        let range = |channels, format| {
            let buffer = SupportedBufferSize::Unknown;
            SupportedStreamConfigRange::new(channels, 44_100, 48_000, buffer, format)
        };
        let device = [
            range(2, SampleFormat::F32),
            range(6, SampleFormat::I16),
            range(6, SampleFormat::I24),
            range(8, SampleFormat::F32),
        ];
        let choose = |channels, rate| choose_config(device.into_iter(), channels, rate);
        let chosen = choose(3, 48_000).unwrap();
        assert_eq!(chosen.channels(), 6);
        assert_eq!(chosen.sample_format(), SampleFormat::I24);
        assert_eq!(chosen.sample_rate(), 48_000);
        // Too many channels, then a rate that the device does not have: an error, not a compromise.
        assert!(choose(9, 48_000).is_err());
        assert!(choose(2, 96_000).is_err());
    }

    /// Chunks and frames have different sizes: no sample may be lost nor shifted between channels.
    #[test]
    fn the_channels_stay_together() {
        let mut buffer = Vec::new();
        // Two chunks of 3 samples on 3 channels, all equal to their position in time.
        for start in [0.0, 3.0] {
            let chunk: Vec<f32> = (0..9).map(|n| start + (n / 3) as f32).collect();
            append(&mut buffer, split_channels(&chunk, 3));
        }
        assert_eq!(take_frame(&mut buffer, 4), vec![[0.0, 1.0, 2.0, 3.0]; 3]);
        assert_eq!(buffer, vec![[4.0, 5.0]; 3]);
    }
}

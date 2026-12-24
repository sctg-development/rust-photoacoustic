// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Replay of a recording as if it came from the microphones.
//!
//! It serves to analyse a recording made on an instrument, and to test the graph with a signal that
//! never changes. The file must therefore be replayed exactly or be refused: a sample format read
//! wrongly would give a believable but false concentration.
//!
//! | Channel | Content |
//! |---|---|
//! | 1, 2 | microphones A and B |
//! | 3 and more | optional, for example the reference of the lock-in; only given by `start_streaming` |

use crate::acquisition::stream::split_channels;
use crate::acquisition::{AudioFrame, RealTimeAudioSource, SharedAudioStream};

use super::AudioSource;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use hound::{WavReader, WavSpec};
use log::{debug, error, info};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

/// Audio source that reads from a WAV file using hound
pub struct FileSource {
    /// Open file, used by `read_frame` only: the streaming task opens its own
    reader: WavReader<BufReader<File>>,
    /// Format written in the header of the file
    spec: WavSpec,
    frame_size: usize,
    /// Samples given so far, both microphones together, for the log
    samples_read: usize,
    // Timing control for real-time simulation
    last_frame_time: Option<Instant>,
    frame_duration: Duration,
    real_time_mode: bool,
    // Real-time streaming support
    streaming: Arc<AtomicBool>,
    /// Task that publishes the frames; `None` while nothing is streamed
    stream_handle: Option<tokio::task::JoinHandle<()>>,
    /// Kept because the streaming task opens the file again
    input_file: String,
}

#[async_trait]
impl RealTimeAudioSource for FileSource {
    /// Publish the frames of the file on `stream`, at the speed of the recording
    ///
    /// The file is read from its beginning, whatever `read_frame` has already given. The stream ends
    /// with the file: it does not loop, because the jump would look like a change of the gas.
    ///
    /// A second call while the stream runs does nothing.
    async fn start_streaming(&mut self, stream: Arc<SharedAudioStream>) -> Result<()> {
        if self.streaming.load(Ordering::Relaxed) {
            return Ok(());
        }

        self.streaming.store(true, Ordering::Relaxed);

        // The task outlives this call: it needs its own copies, `self` cannot move into it.
        let frame_size = self.frame_size;
        let frame_duration = self.frame_duration;
        let streaming = self.streaming.clone();
        let input_file = self.input_file.clone();

        let handle = tokio::spawn(async move {
            // An error here can only be logged: the caller has already received `Ok`. The path and the
            // format were checked by `new`, so only a file removed since then arrives here.
            // Reopen the file in the async context
            let file = match File::open(&input_file) {
                Ok(f) => f,
                Err(e) => {
                    error!("Failed to reopen WAV file: {}", e);
                    return;
                }
            };

            let buf_reader = BufReader::new(file);
            let mut reader = match WavReader::new(buf_reader) {
                Ok(r) => r,
                Err(e) => {
                    error!("Failed to create WAV reader: {}", e);
                    return;
                }
            };

            let spec = reader.spec();
            let mut frame_number = 0u64;
            let mut last_frame_time = Instant::now();

            while streaming.load(Ordering::Relaxed) {
                // The graph averages over seconds: a file given at full speed would fill the queues
                // and lose frames, and the ages of the results would mean nothing.
                // Real-time timing simulation
                let now = Instant::now();
                let elapsed = now.duration_since(last_frame_time);
                if elapsed < frame_duration {
                    let sleep_duration = frame_duration - elapsed;
                    tokio::time::sleep(sleep_duration).await;
                }
                last_frame_time = Instant::now();

                // Read frame from file
                let channels = match Self::read_frame_from_reader(&mut reader, &spec, frame_size) {
                    Ok(channels) if !channels[0].is_empty() => channels,
                    Ok(_) => {
                        info!("Reached end of WAV file, stopping stream");
                        break;
                    }
                    Err(e) => {
                        error!("Error reading WAV frame: {}", e);
                        break;
                    }
                };

                // Numbered from 1; a gap in the numbers tells a subscriber that it has lost a frame.
                frame_number += 1;
                let audio_frame =
                    AudioFrame::from_channels(channels, spec.sample_rate, frame_number);

                // Without subscriber `publish` succeeds: an error means that the stream is closed.
                if let Err(e) = stream.publish(audio_frame).await {
                    error!("Failed to publish file frame: {}", e);
                    break;
                }
            }
            // Otherwise the end of the file would look like a source still in service.
            streaming.store(false, Ordering::Relaxed);
        });

        self.stream_handle = Some(handle);
        Ok(())
    }

    /// Stop the stream at once, in the middle of the file if needed
    ///
    /// The next `start_streaming` begins the file again.
    async fn stop_streaming(&mut self) -> Result<()> {
        self.streaming.store(false, Ordering::Relaxed);

        // The flag alone would let the task finish its sleep: `abort` frees the file now.
        if let Some(handle) = self.stream_handle.take() {
            handle.abort();
        }

        Ok(())
    }

    fn is_streaming(&self) -> bool {
        self.streaming.load(Ordering::Relaxed)
    }

    fn sample_rate(&self) -> u32 {
        self.spec.sample_rate
    }
}

impl FileSource {
    /// Open the WAV file `config.input_file`
    ///
    /// Everything that would prevent a faithful replay is refused here, with a clear message, rather
    /// than during the measurement.
    ///
    /// # Arguments
    ///
    /// * `config` - only `input_file` and `frame_size` are used. The sample rate is the one of the
    ///   file: it cannot be chosen.
    ///
    /// # Errors
    ///
    /// When the file is missing, is not a WAV file, has less than two channels, or has a sample format
    /// other than 16, 24 or 32-bit integer and 32-bit float.
    /// Create a new FileSource for the given WAV file
    pub fn new(config: crate::config::PhotoacousticConfig) -> Result<Self> {
        // Validate that the input file is provided
        if config.input_file.is_none() {
            return Err(anyhow!("Input file is not set in configuration"));
        }
        let input_file = config.input_file.as_ref().unwrap().clone();
        let file_path = Path::new(&input_file);
        if !file_path.exists() {
            return Err(anyhow!("WAV file does not exist: {}", file_path.display()));
        }
        let file = File::open(&file_path)?;
        let buf_reader = BufReader::new(file);
        let reader = WavReader::new(buf_reader)?;
        let spec = reader.spec();

        // Two microphones, then the optional channels of a multitrack recorder (reference of the
        // lock-in for instance). A mono file has lost a microphone: it cannot be replayed.
        if spec.channels < 2 {
            return Err(anyhow!(
                "WAV file must have at least 2 channels, got {}",
                spec.channels
            ));
        }

        // Refused up front: an unknown depth would make every read fail, and look like an empty file.
        let supported = match spec.sample_format {
            hound::SampleFormat::Int => matches!(spec.bits_per_sample, 16 | 24 | 32),
            hound::SampleFormat::Float => spec.bits_per_sample == 32,
        };
        if !supported {
            return Err(anyhow!(
                "Unsupported WAV format: {:?} with {} bits per sample \
                 (supported: 16, 24 or 32-bit integer, 32-bit float)",
                spec.sample_format,
                spec.bits_per_sample
            ));
        }

        // Use frame_size from configuration instead of calculating
        let frame_size = config.frame_size as usize;

        // Calculate frame duration for real-time simulation
        let frame_duration = Duration::from_secs_f64(frame_size as f64 / spec.sample_rate as f64);

        info!("Opened WAV file: {}", file_path.display());
        info!("  Sample rate: {} Hz", spec.sample_rate);
        info!("  Channels: {}", spec.channels);
        info!("  Bits per sample: {}", spec.bits_per_sample);
        info!("  Sample format: {:?}", spec.sample_format);
        info!("  Frame size: {} samples per channel", frame_size);
        info!(
            "  Frame duration: {:.1}ms",
            frame_duration.as_secs_f64() * 1000.0
        );
        info!("  Expected FPS: {:.1}", 1.0 / frame_duration.as_secs_f64());

        Ok(Self {
            reader,
            spec,
            frame_size,
            samples_read: 0,
            last_frame_time: None,
            frame_duration,
            real_time_mode: true,
            streaming: Arc::new(AtomicBool::new(false)),
            stream_handle: None,
            input_file,
        })
    }

    /// Choose the speed of `read_frame`: the one of the recording, or as fast as possible
    ///
    /// The fast mode is for the tests and for the analysis of old recordings. It has no effect on
    /// `start_streaming`.
    /// Enable or disable real-time simulation
    pub fn set_real_time_mode(&mut self, enabled: bool) {
        self.real_time_mode = enabled;
        if !enabled {
            self.last_frame_time = None;
        }
    }

    /// Read the next frame of the file, one vector per channel
    ///
    /// # Returns
    ///
    /// Empty vectors at the end of the file. The last frame may be shorter than `frame_size`.
    ///
    /// # Errors
    ///
    /// When the file is damaged or truncated in the middle of a sample.
    fn read_frame_from_reader(
        reader: &mut WavReader<BufReader<File>>,
        spec: &WavSpec,
        frame_size: usize,
    ) -> Result<Vec<Vec<f32>>> {
        let channels = usize::from(spec.channels);
        let count = frame_size * channels;
        // Full scale is always 1.0, so that a threshold has the same meaning for every format.
        let samples: Vec<f32> = match spec.sample_format {
            hound::SampleFormat::Int => {
                // hound gives every integer depth as i32, without changing its scale.
                let full_scale = 2_f64.powi(i32::from(spec.bits_per_sample) - 1);
                reader
                    .samples::<i32>()
                    .take(count)
                    .map(|x| x.map(|x| (f64::from(x) / full_scale) as f32))
                    .collect::<Result<_, _>>()?
            }
            hound::SampleFormat::Float => reader
                .samples::<f32>()
                .take(count)
                .collect::<Result<_, _>>()?,
        };
        Ok(split_channels(&samples, channels))
    }
}

impl AudioSource for FileSource {
    /// Give the next frame of both microphones, empty at the end of the file
    ///
    /// In real-time mode this blocks the thread until the frame is due. Never call it from an async
    /// task: use `start_streaming` there.
    fn read_frame(&mut self) -> Result<(Vec<f32>, Vec<f32>)> {
        // Real-time timing simulation
        if self.real_time_mode {
            let now = Instant::now();

            // The first frame is given at once: there is nothing to wait for.
            if let Some(last_time) = self.last_frame_time {
                let elapsed = now.duration_since(last_time);
                if elapsed < self.frame_duration {
                    let sleep_duration = self.frame_duration - elapsed;
                    // debug!(
                    //     "File timing: sleeping for {:.1}ms to maintain real-time playback",
                    //     sleep_duration.as_secs_f64() * 1000.0
                    // );
                    std::thread::sleep(sleep_duration);
                }
            }

            self.last_frame_time = Some(Instant::now());
        }

        // This interface has two channels only: the others are not used here.
        let mut channels =
            match Self::read_frame_from_reader(&mut self.reader, &self.spec, self.frame_size) {
                Ok(channels) => channels.into_iter(),
                Err(e) => {
                    // An empty frame ends the replay: what follows a damaged sample is not reliable.
                    error!("Error reading WAV samples: {e}");
                    return Ok((Vec::new(), Vec::new()));
                }
            };
        let channel_a = channels.next().unwrap_or_default();
        let channel_b = channels.next().unwrap_or_default();
        self.samples_read += channel_a.len() + channel_b.len();

        // If we couldn't read any samples, we've reached the end
        if channel_a.is_empty() {
            println!(
                "Reached end of WAV file after reading {} total samples",
                self.samples_read
            );
            return Ok((Vec::new(), Vec::new()));
        }

        // show debug information each 30s only
        if self.samples_read % (self.spec.sample_rate as usize * 30) == 0 {
            debug!(
                "Read {} samples from WAV file (total samples read: {}, real-time mode: {})",
                channel_a.len(),
                self.samples_read,
                self.real_time_mode
            );
        }

        Ok((channel_a, channel_b))
    }

    fn sample_rate(&self) -> u32 {
        self.spec.sample_rate
    }
}

// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Audio streaming module
//!
//! This module provides a shared data structure for streaming audio frames
//! between the acquisition daemon and web clients in real-time.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::{broadcast, RwLock};

/// Represents a frame of audio data with metadata
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AudioFrame {
    /// Channel A audio data
    pub channel_a: Vec<f32>,
    /// Channel B audio data
    pub channel_b: Vec<f32>,
    /// Channels after the two microphones, sampled at the same instants by the same converter
    ///
    /// The first one is usually the reference of the lock-in. Empty with a stereo source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_channels: Vec<Vec<f32>>,
    /// Sample rate of the audio data
    pub sample_rate: u32,
    /// Timestamp when the frame was captured
    pub timestamp: u64,
    /// Sequential frame number
    pub frame_number: u64,
}

impl AudioFrame {
    /// Create a new audio frame
    pub fn new(
        channel_a: Vec<f32>,
        channel_b: Vec<f32>,
        sample_rate: u32,
        frame_number: u64,
    ) -> Self {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;

        Self {
            channel_a,
            channel_b,
            extra_channels: Vec::new(),
            sample_rate,
            timestamp,
            frame_number,
        }
    }

    /// Create a new audio frame from all the channels of a source
    ///
    /// # Arguments
    ///
    /// * `channels` - microphone A, microphone B, then the other channels. A single channel is a mono
    ///   source: microphone B is then silent. A copy of A would make their difference exactly zero,
    ///   which reads as "no gas".
    ///
    /// # Examples
    ///
    /// ```
    /// use rust_photoacoustic::acquisition::AudioFrame;
    ///
    /// let frame = AudioFrame::from_channels(vec![vec![0.1], vec![0.2], vec![0.3]], 48_000, 1);
    /// assert_eq!(frame.channel_b, [0.2]);
    /// assert_eq!(frame.extra_channels, [[0.3]]);
    /// ```
    pub fn from_channels(channels: Vec<Vec<f32>>, sample_rate: u32, frame_number: u64) -> Self {
        let mut channels = channels.into_iter();
        let channel_a = channels.next().unwrap_or_default();
        let channel_b = channels
            .next()
            .unwrap_or_else(|| vec![0.0; channel_a.len()]);
        Self {
            extra_channels: channels.collect(),
            ..Self::new(channel_a, channel_b, sample_rate, frame_number)
        }
    }

    /// Samples of a channel, counted from 1 as on a sound card
    ///
    /// # Returns
    ///
    /// `None` when the source does not have this channel
    pub fn channel(&self, number: usize) -> Option<&[f32]> {
        match number {
            0 => None,
            1 => Some(&self.channel_a),
            2 => Some(&self.channel_b),
            n => self.extra_channels.get(n - 3).map(Vec::as_slice),
        }
    }

    /// Get the duration of this frame in milliseconds
    pub fn duration_ms(&self) -> f64 {
        (self.channel_a.len() as f64 / self.sample_rate as f64) * 1000.0
    }

    /// Check if frame has valid data
    pub fn is_valid(&self) -> bool {
        !self.channel_a.is_empty()
            && !self.channel_b.is_empty()
            && self.channel_a.len() == self.channel_b.len()
            && self
                .extra_channels
                .iter()
                .all(|c| c.len() == self.channel_a.len())
    }

    /// Check if this frame contains actual dual channel data
    /// Returns true only if both channels have data AND they are different. A second channel that is
    /// exactly zero is the one of a mono source: a real converter always gives some noise.
    pub fn is_dual_channel(&self) -> bool {
        !self.channel_a.is_empty()
            && !self.channel_b.is_empty()
            && self.channel_a.len() == self.channel_b.len()
            && self.channel_a != self.channel_b
            && self.channel_b.iter().any(|sample| *sample != 0.0)
    }
}

/// Separate the channels of interleaved samples
///
/// # Arguments
///
/// * `samples` - first sample of every channel, then the second one of every channel, and so on
/// * `channels` - number of channels; 0 is read as 1
///
/// # Returns
///
/// One vector per channel. An incomplete last group is dropped, so that all have the same length.
///
/// # Examples
///
/// ```
/// use rust_photoacoustic::acquisition::stream::split_channels;
///
/// assert_eq!(split_channels(&[1.0, 2.0, 3.0, 4.0, 5.0], 2), [[1.0, 3.0], [2.0, 4.0]]);
/// ```
pub fn split_channels(samples: &[f32], channels: usize) -> Vec<Vec<f32>> {
    let channels = channels.max(1);
    let whole = samples.len() / channels * channels;
    (0..channels)
        .map(|c| {
            samples[..whole]
                .iter()
                .skip(c)
                .step_by(channels)
                .copied()
                .collect()
        })
        .collect()
}

/// Shared audio stream for broadcasting frames to multiple consumers
#[derive(Clone, Debug)]
pub struct SharedAudioStream {
    /// Broadcast sender for real-time streaming
    sender: broadcast::Sender<AudioFrame>,
    /// Latest frame for new subscribers
    latest_frame: Arc<RwLock<Option<AudioFrame>>>,
    /// Stream statistics
    stats: Arc<RwLock<StreamStats>>,
    /// Frames lost by the source or by a late subscriber. Apart from the other statistics because a
    /// late subscriber must not wait for a lock.
    dropped: Arc<AtomicU64>,
}

/// Statistics about the audio stream
#[derive(Debug, Clone, Serialize, Deserialize, rocket_okapi::JsonSchema)]
pub struct StreamStats {
    /// Total number of frames processed
    pub total_frames: u64,
    /// Total number of dropped frames
    pub dropped_frames: u64,
    /// Number of active subscribers
    pub active_subscribers: usize,
    /// Average frames per second
    pub fps: f64,
    /// Last update timestamp
    pub last_update: u64,
    /// Frames processed since last FPS calculation
    pub frames_since_last_update: u64,
    /// Sample rate of the audio stream in Hz
    pub sample_rate: u32,
    /// Whether the stream has dual channels (true) or is mono (false)
    pub dual_channel: bool,
}

impl Default for StreamStats {
    fn default() -> Self {
        Self {
            total_frames: 0,
            dropped_frames: 0,
            active_subscribers: 0,
            fps: 0.0,
            last_update: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            frames_since_last_update: 0,
            sample_rate: 0,
            dual_channel: false,
        }
    }
}

impl SharedAudioStream {
    /// Create a new shared audio stream
    ///
    /// ### Parameters
    /// * `buffer_size` - Size of the broadcast channel buffer
    pub fn new(buffer_size: usize) -> Self {
        let (sender, _) = broadcast::channel(buffer_size);

        Self {
            sender,
            latest_frame: Arc::new(RwLock::new(None)),
            stats: Arc::new(RwLock::new(StreamStats::default())),
            dropped: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Get a receiver for subscribing to the stream
    pub fn subscribe(&self) -> broadcast::Receiver<AudioFrame> {
        self.sender.subscribe()
    }

    /// Publish a new audio frame to all subscribers
    pub async fn publish(&self, frame: AudioFrame) -> Result<()> {
        // Update latest frame
        {
            let mut latest = self.latest_frame.write().await;
            *latest = Some(frame.clone());
        }

        // Update statistics
        {
            let mut stats = self.stats.write().await;
            stats.total_frames += 1;
            stats.frames_since_last_update += 1;
            stats.active_subscribers = self.sender.receiver_count();

            stats.sample_rate = frame.sample_rate;
            stats.dual_channel = frame.is_dual_channel();

            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;

            // Calculate FPS every second
            if now - stats.last_update >= 1000 {
                let time_diff = (now - stats.last_update) as f64 / 1000.0;
                stats.fps = stats.frames_since_last_update as f64 / time_diff;
                stats.last_update = now;
                stats.frames_since_last_update = 0;
            }
        }

        // Broadcast to subscribers
        match self.sender.send(frame) {
            Ok(_) => Ok(()),
            Err(broadcast::error::SendError(_)) => {
                // No active receivers, but this is not an error
                Ok(())
            }
        }
    }

    /// Get the latest frame (for new subscribers)
    pub async fn get_latest_frame(&self) -> Option<AudioFrame> {
        self.latest_frame.read().await.clone()
    }

    /// Get current stream statistics
    pub async fn get_stats(&self) -> StreamStats {
        StreamStats {
            dropped_frames: self.dropped.load(Ordering::Relaxed),
            ..self.stats.read().await.clone()
        }
    }

    /// Count frames that a part of the program will never see
    ///
    /// ### Parameters
    ///
    /// * `frames` - Number of frames, added to `StreamStats::dropped_frames`
    pub fn count_dropped(&self, frames: u64) {
        self.dropped.fetch_add(frames, Ordering::Relaxed);
    }

    /// Get the number of active subscribers
    pub fn subscriber_count(&self) -> usize {
        self.sender.receiver_count()
    }
}

/// Number of frames kept for the late subscribers: two seconds of signal, at least four frames
///
/// The size of a frame in samples used to be taken for this number: about six minutes of signal and
/// 130 MB with frames of 4096 samples. A late analysis then published old values as current ones.
///
/// ### Example
///
/// ```
/// use rust_photoacoustic::acquisition::stream::stream_buffer_frames;
///
/// assert_eq!(stream_buffer_frames(4096, 48_000), 24);
/// ```
pub fn stream_buffer_frames(frame_size: usize, sample_rate: u32) -> usize {
    const SECONDS: usize = 2;
    const MINIMUM: usize = 4;
    (SECONDS * sample_rate as usize)
        .div_ceil(frame_size.max(1))
        .max(MINIMUM)
}

/// Consumer interface for reading from the shared stream
pub struct AudioStreamConsumer {
    receiver: broadcast::Receiver<AudioFrame>,
    stream: SharedAudioStream,
}

impl AudioStreamConsumer {
    /// Create a new consumer from a shared stream
    pub fn new(stream: &SharedAudioStream) -> Self {
        let receiver = stream.subscribe();

        Self {
            receiver,
            stream: stream.clone(),
        }
    }

    /// Get the next frame from the stream
    ///
    /// A late consumer loses the oldest frames. They are counted in the statistics, and the reading
    /// goes on with the oldest frame still available.
    ///
    /// Returns `None` only when the stream is closed. It used to be returned as well when the
    /// consumer was late twice in a row, and the consumer then stopped for ever.
    pub async fn next_frame(&mut self) -> Option<AudioFrame> {
        loop {
            match self.receiver.recv().await {
                Ok(frame) => return Some(frame),
                Err(broadcast::error::RecvError::Closed) => return None,
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    log::warn!("Audio stream consumer lagged behind, skipped {skipped} frames");
                    self.stream.count_dropped(skipped);
                }
            }
        }
    }

    /// Get the latest available frame without waiting
    pub async fn get_latest_frame(&self) -> Option<AudioFrame> {
        self.stream.get_latest_frame().await
    }

    /// Get current stream statistics
    pub async fn get_stats(&self) -> StreamStats {
        self.stream.get_stats().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::{sleep, Duration};

    #[tokio::test]
    async fn test_shared_audio_stream() {
        let stream = SharedAudioStream::new(10);
        let mut consumer = AudioStreamConsumer::new(&stream);

        // Create a test frame
        let frame = AudioFrame::new(vec![0.1, 0.2, 0.3], vec![0.4, 0.5, 0.6], 48000, 1);

        // Publish frame
        stream.publish(frame.clone()).await.unwrap();

        // Consumer should receive the frame
        let received = consumer.next_frame().await.unwrap();
        assert_eq!(received.frame_number, 1);
        assert_eq!(received.channel_a, vec![0.1, 0.2, 0.3]);
    }

    #[tokio::test]
    async fn test_multiple_consumers() {
        let stream = SharedAudioStream::new(10);
        let mut consumer1 = AudioStreamConsumer::new(&stream);
        let mut consumer2 = AudioStreamConsumer::new(&stream);

        let frame = AudioFrame::new(vec![1.0, 2.0], vec![3.0, 4.0], 48000, 42);

        stream.publish(frame.clone()).await.unwrap();

        // Both consumers should receive the same frame
        let frame1 = consumer1.next_frame().await.unwrap();
        let frame2 = consumer2.next_frame().await.unwrap();

        assert_eq!(frame1.frame_number, 42);
        assert_eq!(frame2.frame_number, 42);
    }

    /// A late consumer goes on with the recent frames, and the loss is visible in the statistics.
    #[tokio::test]
    async fn a_late_consumer_loses_frames_and_continues() {
        let stream = SharedAudioStream::new(4);
        let mut consumer = AudioStreamConsumer::new(&stream);
        for number in 1..=10 {
            let frame = AudioFrame::new(vec![0.1], vec![0.2], 48_000, number);
            stream.publish(frame).await.unwrap();
        }
        assert_eq!(consumer.next_frame().await.unwrap().frame_number, 7);
        assert_eq!(consumer.get_stats().await.dropped_frames, 6);
    }

    /// With a copy of A, the difference of the microphones was zero: "no gas" for ever.
    #[test]
    fn the_second_microphone_of_a_mono_source_is_silent() {
        let frame = AudioFrame::from_channels(vec![vec![0.1, 0.2]], 48_000, 1);
        assert_eq!(frame.channel_b, [0.0, 0.0]);
        assert!(frame.is_valid() && !frame.is_dual_channel());
    }

    #[test]
    fn the_buffer_is_a_duration() {
        assert_eq!(stream_buffer_frames(4096, 48_000), 24);
        // Long frames: a consumer still has the time to finish one while another arrives.
        assert_eq!(stream_buffer_frames(65_535, 8_000), 4);
        assert_eq!(stream_buffer_frames(0, 48_000), 96_000);
    }
}

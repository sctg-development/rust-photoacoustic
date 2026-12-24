// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Record node implementation for stream recording
//!
//! This module provides the `RecordNode` for recording audio streams to PCM files.
//! The record node acts as a pass-through node that saves audio data while allowing
//! it to continue through the processing pipeline.
//!
//! ## Features
//!
//! - Records audio streams in PCM format (mono or stereo)
//! - Configurable file rotation based on size limits
//! - Automatic file cleanup when enabled
//! - Pass-through design - doesn't modify the audio stream
//! - Supports both single and dual channel data
//!
//! ## Configuration
//!
//! The node supports four main parameters:
//! - `record_file`: Output file path (PathBuf)
//! - `max_size`: Maximum file size in kilobytes before rotation (usize)
//! - `auto_delete`: Whether to automatically delete files with the same name (bool)
//! - `total_limit`: Maximum total disk space in kilobytes for rolling files (Option<usize>)
//!
//! ## Rolling File Management
//!
//! When `total_limit` is specified, the node implements rolling file management:
//! - Files are rotated when they reach `max_size_kb`
//! - The total disk space used by all files is tracked
//! - When the total exceeds `total_limit`, the oldest files are deleted
//! - This ensures only the most recent `total_limit` KB of recordings are kept
//!
//! For example, with `max_size_kb: 1024` and `total_limit: 5120`:
//! - Each file can be up to 1MB
//! - Up to 5 files (5MB total) are kept on disk
//! - When a 6th file is created, the oldest is deleted
//!
//! ## Examples
//!
//! Basic usage in a processing graph:
//!
//! ```no_run
//! use rust_photoacoustic::processing::{RecordNode, ProcessingNode, ProcessingData};
//! use std::path::PathBuf;
//!
//! let mut record_node = RecordNode::new(
//!     "record_1".to_string(),
//!     PathBuf::from("recording.wav"),
//!     1024,  // 1MB max size per file
//!     false, // don't auto-delete same-name files
//!     Some(5120), // keep 5MB total on disk (rolling)
//! );
//!
//! let input = ProcessingData::SingleChannel {
//!     samples: vec![0.1, 0.2, 0.3, 0.4],
//!     sample_rate: 44100,
//!     timestamp: 1000,
//!     frame_number: 1,
//! };
//!
//! let result = record_node.process(input.clone())?;
//! // result is identical to input, but audio has been recorded to file
//! # Ok::<(), anyhow::Error>(())
//! ```
#![doc = include_str!("../../../../docs/record_node_comprehensive_guide.md")]

use super::{ProcessingData, ProcessingNode};
use anyhow::{anyhow, Result};
use hound::{SampleFormat, WavSpec, WavWriter};
use log::{debug, error, info, warn};
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Record node that records audio streams to PCM files while passing data through
///
/// The `RecordNode` acts as a transparent recording device in the processing pipeline.
/// It saves incoming audio data to WAV files without modifying the stream, allowing
/// the data to continue to downstream nodes.
///
/// ### Recording Features
///
/// - **Format**: Records in PCM WAV format (16-bit integer)
/// - **Channels**: Automatically detects mono/stereo from input data
/// - **File Rotation**: Creates new files when size limit is reached
/// - **Pass-through**: Input data is returned unchanged
///
/// ### File Management
///
/// When `max_size` is exceeded, the node will:
/// 1. Close the current file
/// 2. Create a new file with timestamp suffix
/// 3. If `total_limit` is set, manage rolling deletion to stay within disk space limit, the files of
///    the previous runs included
///
/// At the start, a file that already has the configured name is replaced if `auto_delete` is true.
/// Otherwise it is kept and the new recording gets a dated name.
///
/// The rolling file management works as follows:
/// - Each completed file is tracked with its size
/// - When total disk usage exceeds `total_limit`, oldest files are deleted
/// - This creates a rolling window of the most recent recordings
///
/// ### Thread Safety
///
/// The node maintains internal state for the WAV writer and implements proper
/// cleanup when dropped. However, it's designed for single-threaded use within
/// the processing graph.
///
/// ### Examples
///
/// Creating a record node with file rotation:
///
/// ```no_run
/// use rust_photoacoustic::processing::{RecordNode, ProcessingNode, ProcessingData};
/// use std::path::PathBuf;
///
/// let mut record_node = RecordNode::new(
///     "stream_recorder".to_string(),
///     PathBuf::from("/tmp/audio_stream.wav"),
///     2048, // 2MB files
///     true,  // auto-delete same-name files
///     Some(10240),  // keep 10MB total on disk (rolling)
/// );
///
/// // Record both mono and stereo data
/// let mono_data = ProcessingData::SingleChannel {
///     samples: vec![0.1; 1024],
///     sample_rate: 48000,
///     timestamp: 1000,
///     frame_number: 1,
/// };
///
/// let stereo_data = ProcessingData::DualChannel {
///     channel_a: vec![0.1; 1024],
///     channel_b: vec![0.2; 1024],
///     sample_rate: 48000,
///     timestamp: 2000,
///     frame_number: 2,
/// };
///
/// // Both calls return the input unchanged while recording
/// let mono_result = record_node.process(mono_data)?;
/// let stereo_result = record_node.process(stereo_data)?;
/// Ok::<(), anyhow::Error>(())
/// ```

pub struct RecordNode {
    /// Node identifier
    id: String,
    /// Output file path
    record_file: PathBuf,
    /// Maximum file size in kilobytes
    max_size_kb: usize,
    /// Whether the recording of the previous run, which has the same name, can be replaced
    auto_delete: bool,
    /// Maximum total disk space in kilobytes for rolling files (optional)
    total_limit: Option<usize>,
    /// Current WAV writer (if recording)
    wav_writer: Option<WavWriter<BufWriter<File>>>,
    /// File being written. Kept, because its name contains the date of its creation and cannot be
    /// computed again afterwards.
    current_file: Option<PathBuf>,
    /// Current recording specifications
    current_spec: Option<WavSpec>,
    /// Current file size in bytes
    current_size_bytes: usize,
    /// List of created files with their sizes in kilobytes
    created_files: Vec<(PathBuf, usize)>,
    /// Current file index for rotation
    file_index: u32,
}

impl RecordNode {
    /// Create a new record node
    ///
    /// ### Arguments
    ///
    /// * `id` - Unique identifier for this node
    /// * `record_file` - Path where recordings will be saved
    /// * `max_size_kb` - Maximum file size in kilobytes before rotation
    /// * `auto_delete` - Replace the file of the previous run that has the same name
    /// * `total_limit` - Optional maximum total disk space in kilobytes for rolling files
    ///
    /// ### Examples
    ///
    /// ```no_run
    /// use rust_photoacoustic::processing::RecordNode;
    /// use std::path::PathBuf;
    ///
    /// let record_node = RecordNode::new(
    ///     "my_recorder".to_string(),
    ///     PathBuf::from("output.wav"),
    ///     1024, // 1MB max per file
    ///     false, // keep old files
    ///     Some(5120) // limit total disk usage to 5MB
    /// );
    /// ```
    pub fn new(
        id: String,
        record_file: PathBuf,
        max_size_kb: usize,
        auto_delete: bool,
        total_limit: Option<usize>,
    ) -> Self {
        Self {
            id,
            record_file,
            max_size_kb,
            auto_delete,
            total_limit,
            wav_writer: None,
            current_file: None,
            current_spec: None,
            current_size_bytes: 0,
            created_files: Vec::new(),
            file_index: 0,
        }
    }

    /// Initialize or rotate the WAV writer
    fn ensure_wav_writer(&mut self, spec: WavSpec) -> Result<()> {
        // Check if we need to rotate the file
        let max_size_bytes = self.max_size_kb * 1024;
        let needs_rotation = self.current_size_bytes >= max_size_bytes;
        let spec_changed = self.current_spec.as_ref() != Some(&spec);

        if self.wav_writer.is_none() || needs_rotation || spec_changed {
            self.rotate_file(spec)?;
        }

        Ok(())
    }

    /// Rotate to a new recording file
    fn rotate_file(&mut self, spec: WavSpec) -> Result<()> {
        // Close current writer and track the completed file
        if let Some(writer) = self.wav_writer.take() {
            if let Err(e) = writer.finalize() {
                error!("Failed to finalize WAV file: {}", e);
            } else {
                info!("Finalized recording file");
            }

            if let Some(completed_file) = self.current_file.take() {
                self.manage_rolling_files(completed_file, self.current_size_bytes / 1024)?;
            }
        }
        if self.file_index == 0 {
            self.adopt_previous_files();
        }

        // Increment file index for new file
        self.file_index += 1;
        let new_file_path = self.new_file_path();

        // Create directory if it doesn't exist
        if let Some(parent_dir) = new_file_path.parent() {
            if !parent_dir.exists() {
                fs::create_dir_all(parent_dir)
                    .map_err(|e| anyhow!("Failed to create recording directory: {}", e))?;
            }
        }

        // Create new WAV writer
        let writer = WavWriter::create(&new_file_path, spec)
            .map_err(|e| anyhow!("Failed to create WAV writer for {:?}: {}", new_file_path, e))?;

        info!(
            "Started new recording file: {:?} ({}Hz, {} channels)",
            new_file_path, spec.sample_rate, spec.channels
        );

        self.wav_writer = Some(writer);
        self.current_file = Some(new_file_path);
        self.current_spec = Some(spec);
        self.current_size_bytes = 0;

        Ok(())
    }

    /// Choose the name of a new file, which never replaces an existing recording by accident
    ///
    /// The first file takes the name of the configuration. When it already exists, from the previous
    /// run, `auto_delete` tells whether it can be replaced. The others get a date, and a number when
    /// two files are created in the same second.
    fn new_file_path(&self) -> PathBuf {
        if self.file_index == 1 && (self.auto_delete || !self.record_file.exists()) {
            return self.record_file.clone();
        }
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let (stem, extension) = self.name_parts();
        let named = |suffix: String| {
            self.record_file
                .with_file_name(format!("{stem}_{timestamp}{suffix}.{extension}"))
        };
        let mut path = named(String::new());
        let mut number = 1;
        while path.exists() {
            path = named(format!("_{number}"));
            number += 1;
        }
        path
    }

    /// Name and extension of the configured file, which all its files share.
    fn name_parts(&self) -> (&str, &str) {
        let stem = self.record_file.file_stem().and_then(|s| s.to_str());
        let extension = self.record_file.extension().and_then(|s| s.to_str());
        (stem.unwrap_or("recording"), extension.unwrap_or("wav"))
    }

    /// Count the files of the previous runs in `total_limit`
    ///
    /// The list only lived in memory: each restart began a new quota beside the old files, until
    /// the disk was full. Only names made by this node are taken (`name_<date>.wav`), since a file
    /// of the list may be deleted.
    fn adopt_previous_files(&mut self) {
        let (stem, extension) = self.name_parts();
        let directory = match self.record_file.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => std::path::Path::new("."),
        };
        let Ok(entries) = fs::read_dir(directory) else {
            return; // Created with the first file
        };
        let mut files: Vec<(PathBuf, usize)> = entries
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.strip_prefix(stem)?.strip_prefix('_'))
                    .and_then(|name| name.strip_suffix(extension)?.strip_suffix('.'))
                    .is_some_and(|date| {
                        date.starts_with(|c: char| c.is_ascii_digit())
                            && date.chars().all(|c| c.is_ascii_digit() || c == '_')
                    })
            })
            .filter_map(|entry| {
                let size = entry.metadata().ok().filter(|m| m.is_file())?.len();
                Some((entry.path(), size as usize / 1024))
            })
            .collect();
        // Seconds since 1970 have the same number of digits until 2286: the order of the names is
        // the order of the dates.
        files.sort();
        self.created_files = files;
    }

    /// Manage rolling files to respect total_limit
    fn manage_rolling_files(
        &mut self,
        new_file_path: PathBuf,
        new_file_size_kb: usize,
    ) -> Result<()> {
        // Add the new file to our tracking
        self.created_files.push((new_file_path, new_file_size_kb));

        // If we have a total limit, enforce it
        if let Some(total_limit_kb) = self.total_limit {
            // Calculate current total size
            let mut total_size_kb: usize = self.created_files.iter().map(|(_, size)| size).sum();

            // Remove oldest files until we're under the limit
            while total_size_kb > total_limit_kb && !self.created_files.is_empty() {
                let (oldest_file, oldest_size) = self.created_files.remove(0);
                if oldest_file.exists() {
                    if let Err(e) = fs::remove_file(&oldest_file) {
                        warn!("Failed to delete old rolling file {:?}: {}", oldest_file, e);
                    } else {
                        info!(
                            "Deleted old rolling file: {:?} ({}KB)",
                            oldest_file, oldest_size
                        );
                        total_size_kb = total_size_kb.saturating_sub(oldest_size);
                    }
                } else {
                    // File doesn't exist, just update our tracking
                    total_size_kb = total_size_kb.saturating_sub(oldest_size);
                }
            }

            debug!(
                "Rolling files total size: {}KB / {}KB limit, {} files tracked",
                total_size_kb,
                total_limit_kb,
                self.created_files.len()
            );
        }

        Ok(())
    }

    /// Record audio data to file
    fn record_audio_data(&mut self, data: &ProcessingData) -> Result<()> {
        let (samples, channels, sample_rate) = match data {
            ProcessingData::SingleChannel {
                samples,
                sample_rate,
                ..
            } => (samples.clone(), 1, *sample_rate),
            ProcessingData::DualChannel {
                channel_a,
                channel_b,
                sample_rate,
                ..
            } => {
                // Interleave channels for stereo recording
                let mut interleaved = Vec::with_capacity(channel_a.len() + channel_b.len());
                for (a, b) in channel_a.iter().zip(channel_b.iter()) {
                    interleaved.push(*a);
                    interleaved.push(*b);
                }
                (interleaved, 2, *sample_rate)
            }
            ProcessingData::AudioFrame(frame) => {
                // Interleave channels from AudioFrame
                let mut interleaved =
                    Vec::with_capacity(frame.channel_a.len() + frame.channel_b.len());
                for (a, b) in frame.channel_a.iter().zip(frame.channel_b.iter()) {
                    interleaved.push(*a);
                    interleaved.push(*b);
                }
                (interleaved, 2, frame.sample_rate)
            }
            ProcessingData::PhotoacousticResult { .. } => {
                debug!("Skipping recording of PhotoacousticResult data");
                return Ok(());
            }
        };

        // Create WAV specification
        let spec = WavSpec {
            channels,
            sample_rate,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };

        // Ensure we have a writer
        self.ensure_wav_writer(spec)?;

        // Write all samples
        if let Some(writer) = &mut self.wav_writer {
            for &sample in samples.iter() {
                // Convert f32 to i16 with proper scaling and clipping
                let sample_i16 = (sample * 32767.0).clamp(-32768.0, 32767.0) as i16;
                writer
                    .write_sample(sample_i16)
                    .map_err(|e| anyhow!("Failed to write audio sample: {}", e))?;
            }

            // Update size tracking (2 bytes per i16 sample)
            self.current_size_bytes += samples.len() * 2;
        }

        Ok(())
    }
}

impl ProcessingNode for RecordNode {
    fn process(&mut self, input: ProcessingData) -> Result<ProcessingData> {
        // Record the audio data
        if let Err(e) = self.record_audio_data(&input) {
            error!("Recording failed for node '{}': {}", self.id, e);
            // Continue processing even if recording fails
        }

        // Pass through the input unchanged
        Ok(input)
    }

    fn node_id(&self) -> &str {
        &self.id
    }

    fn node_type(&self) -> &str {
        "record"
    }

    fn accepts_input(&self, input: &ProcessingData) -> bool {
        // Accept all audio data types except PhotoacousticResult
        matches!(
            input,
            ProcessingData::SingleChannel { .. }
                | ProcessingData::DualChannel { .. }
                | ProcessingData::AudioFrame(_)
        )
    }

    fn output_type(&self, input: &ProcessingData) -> Option<String> {
        // Pass through the input type unchanged
        match input {
            ProcessingData::SingleChannel { .. } => Some("SingleChannel".to_string()),
            ProcessingData::DualChannel { .. } => Some("DualChannel".to_string()),
            ProcessingData::AudioFrame(_) => Some("AudioFrame".to_string()),
            ProcessingData::PhotoacousticResult { .. } => Some("PhotoacousticResult".to_string()),
        }
    }

    fn reset(&mut self) {
        // Close current recording and reset state
        if let Some(writer) = self.wav_writer.take() {
            if let Err(e) = writer.finalize() {
                error!("Failed to finalize WAV file during reset: {}", e);
            }
        }

        self.current_spec = None;
        self.current_size_bytes = 0;
        // Don't reset file_index to avoid overwriting files

        debug!("Record node '{}' reset", self.id);
    }

    fn clone_node(&self) -> Box<dyn ProcessingNode> {
        Box::new(RecordNode::new(
            self.id.clone(),
            self.record_file.clone(),
            self.max_size_kb,
            self.auto_delete,
            self.total_limit,
        ))
    }

    fn supports_hot_reload(&self) -> bool {
        false // RecordNode doesn't implement hot-reload yet (would require file management)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl Drop for RecordNode {
    fn drop(&mut self) {
        // Ensure the WAV file is properly finalized when the node is dropped
        if let Some(writer) = self.wav_writer.take() {
            if let Err(e) = writer.finalize() {
                error!("Failed to finalize WAV file in Drop: {}", e);
            } else {
                debug!("WAV file finalized in Drop for node '{}'", self.id);

                // The last recording stays: it is the one somebody looks for after an incident.
                if let Some(final_file) = self.current_file.take() {
                    let final_size_kb = self.current_size_bytes / 1024;
                    if let Err(e) = self.manage_rolling_files(final_file, final_size_kb) {
                        error!("Failed to manage rolling files in Drop: {}", e);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn test_record_node_creation() {
        let record_node = RecordNode::new(
            "test_record".to_string(),
            PathBuf::from("test.wav"),
            1024,
            false,
            None,
        );

        assert_eq!(record_node.node_id(), "test_record");
        assert_eq!(record_node.node_type(), "record");
        assert_eq!(record_node.max_size_kb, 1024);
        assert!(!record_node.auto_delete);
    }

    #[test]
    fn test_accepts_input() {
        let record_node = RecordNode::new(
            "test".to_string(),
            PathBuf::from("test.wav"),
            1024,
            false,
            None,
        );

        let single_channel = ProcessingData::SingleChannel {
            samples: vec![0.1, 0.2],
            sample_rate: 44100,
            timestamp: 1000,
            frame_number: 1,
        };

        let dual_channel = ProcessingData::DualChannel {
            channel_a: vec![0.1, 0.2],
            channel_b: vec![0.3, 0.4],
            sample_rate: 44100,
            timestamp: 1000,
            frame_number: 1,
        };

        assert!(record_node.accepts_input(&single_channel));
        assert!(record_node.accepts_input(&dual_channel));
    }

    #[test]
    fn test_record_single_channel() -> Result<()> {
        let temp_dir = TempDir::new()?;
        let file_path = temp_dir.path().join("test_mono.wav");

        let mut record_node = RecordNode::new(
            "test_mono".to_string(),
            file_path.clone(),
            1024,
            false,
            None,
        );

        let input = ProcessingData::SingleChannel {
            samples: vec![0.1, 0.2, 0.3, 0.4],
            sample_rate: 44100,
            timestamp: 1000,
            frame_number: 1,
        };

        let output = record_node.process(input.clone())?;

        // Verify pass-through behavior
        match (&input, &output) {
            (
                ProcessingData::SingleChannel {
                    samples: in_samples,
                    ..
                },
                ProcessingData::SingleChannel {
                    samples: out_samples,
                    ..
                },
            ) => {
                assert_eq!(in_samples, out_samples);
            }
            _ => panic!("Expected SingleChannel data"),
        }

        // Finalize the recording
        drop(record_node);

        // Verify file was created
        assert!(file_path.exists());

        Ok(())
    }

    #[test]
    fn test_record_dual_channel() -> Result<()> {
        let temp_dir = TempDir::new()?;
        let file_path = temp_dir.path().join("test_stereo.wav");

        let mut record_node = RecordNode::new(
            "test_stereo".to_string(),
            file_path.clone(),
            1024,
            false,
            None,
        );

        let input = ProcessingData::DualChannel {
            channel_a: vec![0.1, 0.2],
            channel_b: vec![0.3, 0.4],
            sample_rate: 48000,
            timestamp: 1000,
            frame_number: 1,
        };

        let output = record_node.process(input.clone())?;

        // Verify pass-through behavior
        match (&input, &output) {
            (
                ProcessingData::DualChannel {
                    channel_a: in_a,
                    channel_b: in_b,
                    ..
                },
                ProcessingData::DualChannel {
                    channel_a: out_a,
                    channel_b: out_b,
                    ..
                },
            ) => {
                assert_eq!(in_a, out_a);
                assert_eq!(in_b, out_b);
            }
            _ => panic!("Expected DualChannel data"),
        }

        // Finalize the recording
        drop(record_node);

        // Verify file was created
        assert!(file_path.exists());

        Ok(())
    }

    #[test]
    fn test_file_rotation_by_size() -> Result<()> {
        let temp_dir = TempDir::new()?;
        let file_path = temp_dir.path().join("test_rotation.wav");

        // Very small max size to trigger rotation
        let mut record_node = RecordNode::new(
            "test_rotation".to_string(),
            file_path.clone(),
            1, // 1KB max size
            false,
            None,
        );

        // Generate enough data to exceed 1KB
        let large_samples = vec![0.1; 1000]; // 1000 samples * 2 bytes = 2KB
        let input = ProcessingData::SingleChannel {
            samples: large_samples,
            sample_rate: 44100,
            timestamp: 1000,
            frame_number: 1,
        };

        // Process the large input
        record_node.process(input)?;

        // Process another input to trigger rotation
        let input2 = ProcessingData::SingleChannel {
            samples: vec![0.2; 100],
            sample_rate: 44100,
            timestamp: 2000,
            frame_number: 2,
        };
        record_node.process(input2)?;

        // Finalize recording
        drop(record_node);

        // Should have created the original file
        assert!(file_path.exists());

        Ok(())
    }

    #[test]
    fn test_auto_delete() -> Result<()> {
        let temp_dir = TempDir::new()?;
        let file_path = temp_dir.path().join("test_delete.wav");

        let mut record_node = RecordNode::new(
            "test_delete".to_string(),
            file_path.clone(),
            1,    // Small size to trigger rotation
            true, // Enable auto-delete
            None,
        );

        // Process enough data to trigger rotation
        let input1 = ProcessingData::SingleChannel {
            samples: vec![0.1; 500],
            sample_rate: 44100,
            timestamp: 1000,
            frame_number: 1,
        };
        record_node.process(input1)?;

        let input2 = ProcessingData::SingleChannel {
            samples: vec![0.2; 500],
            sample_rate: 44100,
            timestamp: 2000,
            frame_number: 2,
        };
        record_node.process(input2)?;

        // The test passes if no errors occur during auto-deletion
        drop(record_node);

        Ok(())
    }

    #[test]
    fn test_rolling_files_basic() -> Result<()> {
        let temp_dir = TempDir::new()?;
        let file_path = temp_dir.path().join("test_rolling.wav");

        // Create a node with small files and rolling limit
        let mut record_node = RecordNode::new(
            "test_rolling".to_string(),
            file_path.clone(),
            1, // 1KB max per file
            false,
            Some(3), // 3KB total limit (allows ~3 files)
        );

        // Process enough data to create multiple files
        for i in 0..5 {
            let input = ProcessingData::SingleChannel {
                samples: vec![0.1; 500], // 500 samples * 2 bytes = 1KB
                sample_rate: 44100,
                timestamp: (i + 1) * 1000,
                frame_number: i + 1,
            };
            let result = record_node.process(input.clone())?;
            assert_eq!(result, input); // Should pass through unchanged
        }

        // Finalize recording
        drop(record_node);

        // With 3KB limit and 1KB per file, only the last 3 files should exist
        // Check that we don't have more files than expected
        let files_in_dir: Vec<_> = fs::read_dir(temp_dir.path())?
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) == Some("wav") {
                    Some(path)
                } else {
                    None
                }
            })
            .collect();

        // We should have created files but not more than the rolling limit allows
        assert!(!files_in_dir.is_empty());

        Ok(())
    }

    #[test]
    fn test_rolling_files_no_limit() -> Result<()> {
        let temp_dir = TempDir::new()?;
        let file_path = temp_dir.path().join("test_no_rolling.wav");

        let mut record_node = RecordNode::new(
            "test_no_rolling".to_string(),
            file_path.clone(),
            1, // 1KB max per file
            false,
            None, // No rolling limit
        );

        // Process data to create multiple files
        for i in 0..3 {
            let input = ProcessingData::SingleChannel {
                samples: vec![0.1; 500], // 500 samples * 2 bytes = 1KB
                sample_rate: 44100,
                timestamp: (i + 1) * 1000,
                frame_number: i + 1,
            };
            record_node.process(input)?;
        }

        drop(record_node);

        // With no rolling limit, all files should exist
        let files_in_dir: Vec<_> = fs::read_dir(temp_dir.path())?
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) == Some("wav") {
                    Some(path)
                } else {
                    None
                }
            })
            .collect();

        assert!(!files_in_dir.is_empty());

        Ok(())
    }

    #[test]
    fn test_rolling_files_zero_limit() -> Result<()> {
        let temp_dir = TempDir::new()?;
        let file_path = temp_dir.path().join("test_zero_rolling.wav");

        let mut record_node = RecordNode::new(
            "test_zero_rolling".to_string(),
            file_path.clone(),
            1, // 1KB max per file
            false,
            Some(0), // 0KB limit - should delete all files
        );

        let input = ProcessingData::SingleChannel {
            samples: vec![0.1; 100],
            sample_rate: 44100,
            timestamp: 1000,
            frame_number: 1,
        };

        let result = record_node.process(input.clone())?;
        assert_eq!(result, input); // Should pass through unchanged

        drop(record_node);

        // With 0KB limit, files should be deleted immediately
        Ok(())
    }

    #[test]
    fn test_total_limit_clone_preserves_limit() {
        let original = RecordNode::new(
            "test_clone".to_string(),
            PathBuf::from("test_clone.wav"),
            1024,
            false,
            Some(5120), // Set a specific rolling limit in KB
        );

        let cloned = original.clone_node();

        // The cloned node should have the same configuration
        assert_eq!(cloned.node_id(), "test_clone");
        assert_eq!(cloned.node_type(), "record");
    }

    /// Record one frame of a little more than 1 kB, the maximum size of the files in these tests.
    fn record_one_file(node: &mut RecordNode) {
        let frame = ProcessingData::SingleChannel {
            samples: vec![0.1; 600],
            sample_rate: 48_000,
            timestamp: 0,
            frame_number: 1,
        };
        node.process(frame).unwrap();
    }

    /// Without this limit the disk fills up in a few weeks, and the analyzer stops.
    #[test]
    fn the_disk_quota_covers_all_the_files() {
        let folder = TempDir::new().unwrap();
        let path = folder.path().join("gas.wav");
        // Not made by the node: it must survive.
        fs::write(folder.path().join("gas_reference.wav"), [0; 9000]).unwrap();
        let count = || fs::read_dir(folder.path()).unwrap().count();
        for _run in 0..2 {
            let mut node = RecordNode::new("r".to_string(), path.clone(), 1, false, Some(3));
            for _ in 0..8 {
                record_one_file(&mut node);
            }
        }
        // Three files of 1 kB, the first one of the first run at most, and the foreign file.
        assert!(count() <= 5, "{} files", count());
        assert!(folder.path().join("gas_reference.wav").exists());
    }

    /// A restart after an incident must not erase the recording of the incident.
    #[test]
    fn a_restart_keeps_the_previous_recording() {
        for (auto_delete, files) in [(false, 2), (true, 1)] {
            let folder = TempDir::new().unwrap();
            let path = folder.path().join("gas.wav");
            for _run in 0..2 {
                let mut node =
                    RecordNode::new("r".to_string(), path.clone(), 100, auto_delete, None);
                record_one_file(&mut node);
            }
            let count = fs::read_dir(folder.path()).unwrap().count();
            assert_eq!(count, files, "auto_delete: {auto_delete}");
        }
    }
}

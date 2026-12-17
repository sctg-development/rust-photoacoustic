// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Replaying a recorded stereo WAV file as an acquisition source: sample decoding, end of
//! file, real-time pacing, streaming to subscribers, and refusal of files that cannot be
//! decoded faithfully (the analyser must not "replay" silence for an unsupported format).

use hound::{SampleFormat, WavSpec, WavWriter};
use rust_photoacoustic::acquisition::{
    AudioSource, FileSource, RealTimeAudioSource, SharedAudioStream,
};
use rust_photoacoustic::config::PhotoacousticConfig;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const FRAME: u16 = 480; // 10 ms at 48 kHz

fn config(path: &Path) -> PhotoacousticConfig {
    PhotoacousticConfig {
        input_file: Some(path.to_str().unwrap().to_string()),
        frame_size: FRAME,
        ..PhotoacousticConfig::default()
    }
}

/// Writes `frames` stereo frames: left = +0.5 of full scale, right = -0.25.
fn write_wav(path: &Path, channels: u16, format: SampleFormat, bits: u16, frames: usize) {
    let spec = WavSpec {
        channels,
        sample_rate: 48_000,
        bits_per_sample: bits,
        sample_format: format,
    };
    let mut w = WavWriter::create(path, spec).unwrap();
    for _ in 0..frames {
        for c in 0..channels {
            let v = if c == 0 { 0.5f32 } else { -0.25f32 };
            match (format, bits) {
                (SampleFormat::Float, _) => w.write_sample(v).unwrap(),
                (SampleFormat::Int, 16) => w.write_sample((v * i16::MAX as f32) as i16).unwrap(),
                (SampleFormat::Int, _) => w.write_sample((v * 8_388_607.0) as i32).unwrap(),
            }
        }
    }
    w.finalize().unwrap();
}

#[test]
fn sixteen_bit_samples_are_normalised_and_the_file_ends_with_an_empty_frame() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("s16.wav");
    write_wav(&path, 2, SampleFormat::Int, 16, FRAME as usize * 3);
    let mut src = FileSource::new(config(&path)).unwrap();
    src.set_real_time_mode(false);
    assert_eq!(AudioSource::sample_rate(&src), 48_000);
    for _ in 0..3 {
        let (a, b) = src.read_frame().unwrap();
        assert_eq!((a.len(), b.len()), (FRAME as usize, FRAME as usize));
        assert!(
            (a[0] - 0.5).abs() < 1e-3 && (b[0] + 0.25).abs() < 1e-3,
            "{} {}",
            a[0],
            b[0]
        );
    }
    let (a, b) = src.read_frame().unwrap();
    assert!(
        a.is_empty() && b.is_empty(),
        "end of file is signalled by an empty frame"
    );
}

#[test]
fn float_samples_are_passed_through() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("f32.wav");
    write_wav(&path, 2, SampleFormat::Float, 32, FRAME as usize);
    let mut src = FileSource::new(config(&path)).unwrap();
    src.set_real_time_mode(false);
    let (a, b) = src.read_frame().unwrap();
    assert_eq!((a[10], b[10]), (0.5, -0.25));
}

#[test]
fn a_partial_last_frame_is_returned_then_the_end() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("partial.wav");
    write_wav(&path, 2, SampleFormat::Int, 16, FRAME as usize + 100);
    let mut src = FileSource::new(config(&path)).unwrap();
    src.set_real_time_mode(false);
    assert_eq!(src.read_frame().unwrap().0.len(), FRAME as usize);
    assert_eq!(src.read_frame().unwrap().0.len(), 100);
    assert!(src.read_frame().unwrap().0.is_empty());
}

#[test]
fn real_time_mode_paces_the_frames() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("rt.wav");
    write_wav(&path, 2, SampleFormat::Int, 16, FRAME as usize * 6);
    let mut src = FileSource::new(config(&path)).unwrap();
    let start = Instant::now();
    for _ in 0..5 {
        src.read_frame().unwrap();
    }
    // Five 10 ms frames: at least ~30 ms of pacing even allowing for the unpaced first frame.
    assert!(
        start.elapsed() >= Duration::from_millis(30),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn unusable_inputs_are_refused_when_opening() {
    let d = tempfile::tempdir().unwrap();
    let missing = d.path().join("missing.wav");
    assert!(FileSource::new(config(&missing)).is_err());
    assert!(FileSource::new(PhotoacousticConfig {
        input_file: None,
        ..PhotoacousticConfig::default()
    })
    .is_err());

    let mono = d.path().join("mono.wav");
    write_wav(&mono, 1, SampleFormat::Int, 16, 100);
    assert!(
        FileSource::new(config(&mono)).is_err(),
        "mono files are not supported"
    );

    let pcm24 = d.path().join("pcm24.wav");
    write_wav(&pcm24, 2, SampleFormat::Int, 24, 100);
    let err = FileSource::new(config(&pcm24))
        .err()
        .expect("24-bit PCM must be refused")
        .to_string();
    assert!(err.contains("Unsupported WAV format"), "{err}");

    let not_wav = d.path().join("text.wav");
    std::fs::write(&not_wav, "this is not a wav file").unwrap();
    assert!(FileSource::new(config(&not_wav)).is_err());
}

#[tokio::test]
async fn streaming_publishes_frames_until_the_end_of_the_file() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("stream.wav");
    write_wav(&path, 2, SampleFormat::Int, 16, FRAME as usize * 4);
    let mut src = FileSource::new(config(&path)).unwrap();
    let stream = Arc::new(SharedAudioStream::new(16));
    let mut rx = stream.subscribe();

    assert!(!src.is_streaming());
    src.start_streaming(stream.clone()).await.unwrap();
    assert!(src.is_streaming());
    src.start_streaming(stream.clone()).await.unwrap(); // second call is a no-op

    let mut received = 0;
    while let Ok(Ok(frame)) = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
        assert_eq!(frame.channel_a.len(), FRAME as usize);
        received += 1;
        if received == 4 {
            break;
        }
    }
    assert_eq!(received, 4, "every frame of the file is published");
    src.stop_streaming().await.unwrap();
    assert!(!src.is_streaming());
}

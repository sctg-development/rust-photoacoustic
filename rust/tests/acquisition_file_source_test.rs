// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Replaying a recorded WAV file as an acquisition source: sample decoding, end of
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

/// Configuration that replays `path`, with short frames to keep the tests fast.
fn config(path: &Path) -> PhotoacousticConfig {
    PhotoacousticConfig {
        input_file: Some(path.to_str().unwrap().to_string()),
        // The sample rate is not set on purpose: the source must take the one of the file.
        frame_size: FRAME,
        ..PhotoacousticConfig::default()
    }
}

/// Writes a file with a constant signal, different on the first channel to detect an exchange.
///
/// The other channels all have the value of the second one.
/// Writes `frames` stereo frames: left = +0.5 of full scale, right = -0.25.
fn write_wav(path: &Path, channels: u16, format: SampleFormat, bits: u16, frames: usize) {
    // Also writes formats that the source refuses: the tests of the refusals need real files.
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
            // Written at the full scale of each format: the reader must find the same values for all.
            match (format, bits) {
                (SampleFormat::Float, _) => w.write_sample(v).unwrap(),
                (SampleFormat::Int, 16) => w.write_sample((v * i16::MAX as f32) as i16).unwrap(),
                (SampleFormat::Int, 8) => w.write_sample((v * 127.0) as i32).unwrap(),
                (SampleFormat::Int, _) => w.write_sample((v * 8_388_607.0) as i32).unwrap(),
            }
        }
    }
    // The size is written in the header here; without it the file would look empty.
    w.finalize().unwrap();
}

/// The usual format. The empty frame is what tells the acquisition loop to stop.
#[test]
fn sixteen_bit_samples_are_normalised_and_the_file_ends_with_an_empty_frame() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("s16.wav");
    write_wav(&path, 2, SampleFormat::Int, 16, FRAME as usize * 3);
    let mut src = FileSource::new(config(&path)).unwrap();
    // Without waiting: this test looks at the values, another one at the timing.
    src.set_real_time_mode(false);
    assert_eq!(AudioSource::sample_rate(&src), 48_000);
    for _ in 0..3 {
        let (a, b) = src.read_frame().unwrap();
        // A difference of length would shift one microphone against the other.
        assert_eq!((a.len(), b.len()), (FRAME as usize, FRAME as usize));
        assert!(
            // The writer rounds to a step of 1/32767, the reader divides by 32768.
            (a[0] - 0.5).abs() < 1e-3 && (b[0] + 0.25).abs() < 1e-3,
            "{} {}",
            a[0],
            b[0]
        );
    }
    // Not an error: reaching the end of a recording is normal.
    let (a, b) = src.read_frame().unwrap();
    assert!(
        a.is_empty() && b.is_empty(),
        "end of file is signalled by an empty frame"
    );
}

/// A float file already has its full scale at 1.0: exact equality, no conversion may touch it.
#[test]
fn float_samples_are_passed_through() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("f32.wav");
    write_wav(&path, 2, SampleFormat::Float, 32, FRAME as usize);
    let mut src = FileSource::new(config(&path)).unwrap();
    src.set_real_time_mode(false);
    let (a, b) = src.read_frame().unwrap();
    // Both values are exact in binary, so the comparison needs no tolerance.
    assert_eq!((a[10], b[10]), (0.5, -0.25));
}

/// The end of a recording is kept, even shorter than a frame. The nodes must accept this length.
#[test]
fn a_partial_last_frame_is_returned_then_the_end() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("partial.wav");
    // One full frame, then 100 samples.
    write_wav(&path, 2, SampleFormat::Int, 16, FRAME as usize + 100);
    let mut src = FileSource::new(config(&path)).unwrap();
    src.set_real_time_mode(false);
    assert_eq!(src.read_frame().unwrap().0.len(), FRAME as usize);
    // Neither completed with zeros, which would look like a dead microphone, nor dropped.
    assert_eq!(src.read_frame().unwrap().0.len(), 100);
    assert!(src.read_frame().unwrap().0.is_empty());
}

/// The replay lasts as long as the recording: the averages of the graph count in real seconds.
#[test]
fn real_time_mode_paces_the_frames() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("rt.wav");
    write_wav(&path, 2, SampleFormat::Int, 16, FRAME as usize * 6);
    let mut src = FileSource::new(config(&path)).unwrap();
    // The real-time mode is the default: nothing to enable.
    let start = Instant::now();
    // Fewer frames than in the file: the end must not shorten the measurement.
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

/// Each refusal happens before the measurement starts, when somebody still looks at the screen.
#[test]
fn unusable_inputs_are_refused_when_opening() {
    let d = tempfile::tempdir().unwrap();
    // No file, then no name at all.
    let missing = d.path().join("missing.wav");
    assert!(FileSource::new(config(&missing)).is_err());
    // Happens when the user selects the file source and forgets the name.
    assert!(FileSource::new(PhotoacousticConfig {
        input_file: None,
        ..PhotoacousticConfig::default()
    })
    .is_err());

    // The measurement is the difference of two microphones: one is not enough.
    let mono = d.path().join("mono.wav");
    write_wav(&mono, 1, SampleFormat::Int, 16, 100);
    assert!(
        FileSource::new(config(&mono)).is_err(),
        "mono files are not supported"
    );

    // 8 bits: the steps would be larger than any photoacoustic signal.
    let pcm8 = d.path().join("pcm8.wav");
    write_wav(&pcm8, 2, SampleFormat::Int, 8, 100);
    // The message is checked: it must say what is wrong, not only that something is.
    let err = FileSource::new(config(&pcm8))
        .err()
        .expect("8-bit PCM must be refused")
        .to_string();
    assert!(err.contains("Unsupported WAV format"), "{err}");

    // The extension proves nothing.
    let not_wav = d.path().join("text.wav");
    // The usual mistake is a file of another program renamed by hand. It must be refused by the
    // check of its header, and not be read as noise.
    std::fs::write(&not_wav, "this is not a wav file").unwrap();
    assert!(FileSource::new(config(&not_wav)).is_err());
}

/// The way used by the daemon. Subscribed before the start, so that no frame can be missed.
#[tokio::test]
async fn streaming_publishes_frames_until_the_end_of_the_file() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("stream.wav");
    write_wav(&path, 2, SampleFormat::Int, 16, FRAME as usize * 4);
    let mut src = FileSource::new(config(&path)).unwrap();
    // 16 frames of queue for a file of 4: a slow computer cannot make this test lose one.
    let stream = Arc::new(SharedAudioStream::new(16));
    let mut rx = stream.subscribe();

    // The state seen from outside must follow each order.
    assert!(!src.is_streaming());
    src.start_streaming(stream.clone()).await.unwrap();
    assert!(src.is_streaming());
    src.start_streaming(stream.clone()).await.unwrap(); // second call is a no-op

    // The timeout only bounds a failure: the file lasts 40 ms.
    let mut received = 0;
    while let Ok(Ok(frame)) = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
        assert_eq!(frame.channel_a.len(), FRAME as usize);
        received += 1;
        // Leaves before the timeout, which would add two seconds to each run.
        if received == 4 {
            break;
        }
    }
    assert_eq!(received, 4, "every frame of the file is published");
    // Also after the end of the file: the daemon does not know whether it was reached.
    src.stop_streaming().await.unwrap();
    assert!(!src.is_streaming());
}

/// A multitrack recorder writes 24 bits, and the reference of the lock-in on the third track.
#[tokio::test]
async fn a_multitrack_24_bit_file_keeps_every_channel() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("multitrack.wav");
    // Four tracks: two microphones, the reference, and one more that nobody uses.
    write_wav(&path, 4, SampleFormat::Int, 24, FRAME as usize);

    // The old interface gives the two microphones and ignores the rest.
    let mut stereo = FileSource::new(config(&path)).unwrap();
    stereo.set_real_time_mode(false);
    let (a, b) = stereo.read_frame().unwrap();
    assert_eq!((a.len(), b.len()), (FRAME as usize, FRAME as usize));

    // The stream gives everything.
    let mut src = FileSource::new(config(&path)).unwrap();
    let stream = Arc::new(SharedAudioStream::new(4));
    let mut rx = stream.subscribe();
    src.start_streaming(stream.clone()).await.unwrap();
    // The two unwraps: arrived in time, and not lost.
    let frame = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    src.stop_streaming().await.unwrap();
    // Position 7 is arbitrary, the signal is constant. The tolerance is far below a 16-bit step:
    // the test fails if the 24 bits are cut.
    assert!((frame.channel(1).unwrap()[7] - 0.5).abs() < 1e-6);
    // Channels are counted from 1, as on the front panel of a recorder.
    for number in [2, 3, 4] {
        let channel = frame.channel(number).unwrap();
        assert_eq!(channel.len(), FRAME as usize);
        assert!((channel[7] + 0.25).abs() < 1e-6);
    }
    // Asking for a channel that does not exist is not a crash: the lock-in reports `no_reference`.
    assert!(frame.channel(5).is_none());
}

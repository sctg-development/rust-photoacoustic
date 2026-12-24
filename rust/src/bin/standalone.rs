// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

use anyhow::{Context, Result};
use clap::Parser;
use rust_photoacoustic::preprocessing::filter::{BandpassFilter, Filter};
use rust_photoacoustic::{acquisition, config::PhotoacousticConfig, spectral};

use std::path::PathBuf;

/// Water vapor analyzer using photoacoustic spectroscopy
/// Options of the command line
#[derive(Debug, Parser)]
#[command(author, version, about, long_about = None)]
pub struct Args {
    /// Audio input device
    #[arg(long)]
    input_device: Option<String>,

    /// Input audio file (WAV format)
    #[arg(long)]
    input_file: Option<PathBuf>,

    /// Excitation frequency in Hz
    #[arg(long, default_value_t = 2000.0)]
    frequency: f32,

    /// Filter bandwidth in Hz
    #[arg(long, default_value_t = 100.0)]
    bandwidth: f32,

    /// Output file for results (JSON)
    #[arg(long)]
    output: Option<PathBuf>,

    /// Window size for FFT analysis
    #[arg(long, default_value_t = 4096)]
    frame_size: usize,

    /// Number of spectra to average
    #[arg(long, default_value_t = 10)]
    averages: usize,
}

#[rocket::main]
async fn main() -> Result<()> {
    env_logger::init();
    let args = Args::parse();

    // Written before the source is opened: a sound card may take seconds to answer.
    println!("Flexible Gas Analyzer");
    println!("--------------------");

    let input_file: Option<String> = args
        .input_file
        .as_ref()
        .map(|p| p.to_string_lossy().to_string());

    let config = PhotoacousticConfig {
        input_device: args.input_device.clone(),
        input_file: args
            .input_file
            .clone()
            .map(|p| p.to_string_lossy().to_string()),
        input_channels: None, // Two microphones: the default settings of the device
        frequency: args.frequency,
        sample_rate: 48000, // Default sample rate
        bandwidth: args.bandwidth,
        frame_size: args.frame_size.try_into()?,
        averages: args.averages.try_into()?,
        precision: 16,              // Default precision,
        simulated_source: None,     // No simulated source in standalone mode
        record_consumer: false,     // No record consumer in standalone mode
        record_file: String::new(), // No record file in standalone mode
    };
    // Determine input source (device or file)
    // A device wins over a file, and the default sound card is used when neither is given.
    let source = if let Some(device) = &args.input_device {
        println!("Using audio device: {}", device);
        acquisition::get_audio_source_from_device(config)?
    } else if let Some(file_path) = &args.input_file {
        println!("Using audio file: {}", file_path.display());
        acquisition::get_audio_source_from_file(config)?
    } else {
        println!("No input source specified. Using default device.");
        acquisition::get_default_audio_source(config)?
    };

    // Process audio data
    println!("Processing audio data...");
    let result = process_audio(source, &args)?;

    // Output results
    if let Some(output_path) = args.output {
        println!("Saving results to: {}", output_path.display());
        std::fs::write(output_path, serde_json::to_string_pretty(&result)?)?;
    } else {
        println!("Results:");
        println!("- Frequency: {:.1} Hz", result.frequency);
        println!("- Amplitude: {:.6} (1.0 = full scale)", result.amplitude);
    }

    Ok(())
}

/// Strongest line found near the expected frequency
///
/// No concentration: this program knows no calibration, and an invented value could be believed.
/// The analyzer itself computes it, with the polynomial of its configuration.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct AnalysisResult {
    /// Frequency of the line, in Hz
    frequency: f32,
    /// Its amplitude after the difference of the microphones, 1.0 being full scale
    amplitude: f32,
    /// Moment of the measurement
    timestamp: chrono::DateTime<chrono::Utc>,
}

/// Measure the photoacoustic line of a source
///
/// The two microphones receive the signal in opposition: their difference doubles it and removes the
/// ambient noise.
///
/// ### Errors
///
/// Returns an error if the source gives fewer than two frames, or if the band contains no line.
fn process_audio(
    mut source: Box<dyn acquisition::AudioSource>,
    args: &Args,
) -> Result<AnalysisResult> {
    let sample_rate = source.sample_rate();
    let filter = BandpassFilter::new(args.frequency, args.bandwidth).with_sample_rate(sample_rate);
    let mut analyzer = spectral::create_spectral_analyzer(args.frame_size, args.averages);

    let mut spectrum = None;
    // One frame more than asked: during the first one the filter is still starting.
    for number in 0..=args.averages {
        let (left, right) = match source.read_frame() {
            Ok(frame) => frame,
            // A short file still gives a result, with fewer averages.
            Err(e) if spectrum.is_some() => {
                eprintln!("Stopped after {} frame(s): {e:#}", number - 1);
                break;
            }
            Err(e) => return Err(e),
        };
        let difference: Vec<f32> = left.iter().zip(&right).map(|(l, r)| l - r).collect();
        let filtered = filter.apply(&difference);
        if number == 0 {
            continue;
        }
        // The last frame of a file is often incomplete. Completing it with zeros would lower the
        // amplitude.
        if filtered.len() < args.frame_size {
            break;
        }
        spectrum = Some(analyzer.analyze(&filtered, sample_rate)?);
    }

    // Only the last spectrum is needed: the analyzer has already averaged the previous ones in it.
    let spectrum = spectrum.context("The source is too short: at least two frames are needed")?;
    let (frequency, amplitude) = spectrum
        .frequencies
        .iter()
        .zip(&spectrum.amplitudes)
        .filter(|(f, _)| (**f - args.frequency).abs() <= args.bandwidth / 2.0)
        .max_by(|a, b| a.1.total_cmp(b.1))
        .context(
            "The band is narrower than the resolution: increase --frame-size or --bandwidth",
        )?;

    Ok(AnalysisResult {
        frequency: *frequency,
        amplitude: *amplitude,
        timestamp: chrono::Utc::now(),
    })
}

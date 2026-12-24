// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Runs the command-line tools end to end on real WAV files.
//!
//! The tools are the laboratory side of the analyser (signal generation, offline filtering,
//! spectrum inspection, key generation, configuration checking). Each test launches the
//! compiled binary, so the coverage tool also measures the code that only runs in `main`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn run(bin: &str, args: &[&str]) -> Output {
    Command::new(bin)
        .args(args)
        .output()
        .expect("binary must start")
}

fn ok(bin: &str, args: &[&str]) -> Output {
    let out = run(bin, args);
    assert!(
        out.status.success(),
        "{bin} {args:?} failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn failing(bin: &str, args: &[&str]) {
    assert!(
        !run(bin, args).status.success(),
        "{bin} {args:?} should have failed"
    );
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn tmp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

const NOISE: &str = env!("CARGO_BIN_EXE_noise_generator");
const SPECTRUM: &str = env!("CARGO_BIN_EXE_analyze_spectrum");
const FILTERS: &str = env!("CARGO_BIN_EXE_filters");
const DIFFERENTIAL: &str = env!("CARGO_BIN_EXE_differential");
const KEYGEN: &str = env!("CARGO_BIN_EXE_rs256keygen");
const DEBUG_CONFIG: &str = env!("CARGO_BIN_EXE_debug_config");

/// Generates a short WAV with the noise generator and returns (channels, samples per channel).
fn generate(path: &Path, extra: &[&str]) -> (u16, u32) {
    let mut args = vec!["-o", s(path), "-d", "1", "-s", "48000"];
    args.extend_from_slice(extra);
    ok(NOISE, &args);
    let r = hound::WavReader::open(path).expect("valid wav");
    (r.spec().channels, r.duration())
}

#[test]
fn noise_generator_produces_every_signal_type() {
    let d = tmp();
    for (name, extra) in [
        ("white", vec![]),
        ("mono", vec!["-c", "1"]),
        ("correlated", vec!["--correlated", "-r", "0.5"]),
        ("mock", vec!["--noise-type", "mock"]),
        (
            "helm_am",
            vec![
                "--noise-type",
                "helmholtz",
                "--modulation-mode",
                "amplitude",
            ],
        ),
        (
            "helm_pulse",
            vec!["--noise-type", "helmholtz", "--modulation-mode", "pulsed"],
        ),
    ] {
        let path: PathBuf = d.path().join(format!("{name}.wav"));
        let (channels, frames) = generate(&path, &extra);
        assert_eq!(frames, 48_000, "{name}: one second at 48 kHz");
        assert_eq!(channels, if name == "mono" { 1 } else { 2 }, "{name}");
    }
}

#[test]
fn noise_generator_rejects_invalid_parameters() {
    let d = tmp();
    let out = d.path().join("x.wav");
    failing(NOISE, &["-o", s(&out), "--noise-type", "pink"]);
    failing(
        NOISE,
        &[
            "-o",
            s(&out),
            "--noise-type",
            "helmholtz",
            "--modulation-mode",
            "chirp",
        ],
    );
    failing(NOISE, &["-o", s(&out), "-s", "12345"]);
    failing(NOISE, &["-o", s(&out), "-c", "3"]);
    failing(NOISE, &[]);
}

#[test]
fn spectrum_analyzer_reports_on_a_generated_signal() {
    let d = tmp();
    let wav = d.path().join("mock.wav");
    generate(&wav, &["--noise-type", "mock"]);
    let out = ok(SPECTRUM, &[s(&wav)]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("Sample rate: 48000 Hz"));
    ok(
        SPECTRUM,
        &[
            s(&wav),
            "-t",
            "2000",
            "-r",
            "50",
            "--fft-size",
            "4096",
            "-f",
        ],
    );
    ok(SPECTRUM, &[s(&wav), "-c", "-p", "0.25"]);
    failing(SPECTRUM, &["/no/such/file.wav"]);
}

#[test]
fn filters_tool_processes_every_filter_type() {
    let d = tmp();
    let input = d.path().join("in.wav");
    generate(&input, &[]);
    for (i, t) in [
        "bandpass",
        "lowpass",
        "highpass",
        "butter-bandpass",
        "butter-lowpass",
        "butter-highpass",
    ]
    .iter()
    .enumerate()
    {
        let output = d.path().join(format!("out{i}.wav"));
        ok(
            FILTERS,
            &[
                "-i",
                s(&input),
                "-o",
                s(&output),
                "-t",
                t,
                "-g",
                "2.0",
                "-n",
                "2",
            ],
        );
        let r = hound::WavReader::open(&output).unwrap();
        assert_eq!(r.spec().channels, 2, "{t} keeps the channel layout");
        assert_eq!(r.duration(), 48_000, "{t} keeps the length");
    }
    // Single-channel processing.
    let one = d.path().join("one.wav");
    ok(FILTERS, &["-i", s(&input), "-o", s(&one), "-l", "0"]);
    failing(FILTERS, &["-i", "/no/such.wav", "-o", s(&one)]);
}

#[test]
fn differential_tool_supports_its_three_modes() {
    let d = tmp();
    let stereo = d.path().join("stereo.wav");
    let mono_a = d.path().join("a.wav");
    let mono_b = d.path().join("b.wav");
    generate(&stereo, &[]);
    generate(&mono_a, &["-c", "1"]);
    generate(&mono_b, &["-c", "1"]);
    for mode in ["left-minus-right", "right-minus-left"] {
        let out = d.path().join(format!("{mode}.wav"));
        ok(
            DIFFERENTIAL,
            &["-i", s(&stereo), "-o", s(&out), "-m", mode, "-g", "1.5"],
        );
        assert_eq!(hound::WavReader::open(&out).unwrap().spec().channels, 1);
    }
    let out = d.path().join("f1f2.wav");
    ok(
        DIFFERENTIAL,
        &[
            "-i",
            s(&mono_a),
            "-2",
            s(&mono_b),
            "-o",
            s(&out),
            "-m",
            "file1-minus-file2",
        ],
    );
    // A stereo file is not a valid input for the two-file mode and vice versa.
    failing(
        DIFFERENTIAL,
        &["-i", s(&mono_a), "-o", s(&out), "-m", "left-minus-right"],
    );
    failing(
        DIFFERENTIAL,
        &["-i", s(&mono_a), "-o", s(&out), "-m", "file1-minus-file2"],
    );
    failing(DIFFERENTIAL, &["-i", "/no/such.wav", "-o", s(&out)]);
}

#[test]
fn key_generator_writes_a_matching_pem_pair() {
    let d = tmp();
    let (public, private) = (d.path().join("pub.key"), d.path().join("private.key"));
    ok(
        KEYGEN,
        &[
            "--out-pub-key",
            s(&public),
            "--out-private-key",
            s(&private),
            "--length",
            "2048",
        ],
    );
    let public = std::fs::read_to_string(public).unwrap();
    let private = std::fs::read_to_string(private).unwrap();
    assert!(public.contains("BEGIN RSA PUBLIC KEY"), "{public}");
    assert!(private.contains("BEGIN RSA PRIVATE KEY"), "{private}");
}

#[test]
fn config_checker_accepts_the_example_and_rejects_garbage() {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("config.example.yaml");
    let out = ok(DEBUG_CONFIG, &["-i", s(&example)]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("Validation succeeded"));
    let d = tmp();
    let bad = d.path().join("bad.yaml");
    std::fs::write(&bad, "visualization: [this is: not valid").unwrap();
    // Regression: the tool used to print "Validation failed" and still exit with status 0.
    let out = run(DEBUG_CONFIG, &["-i", s(&bad)]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("Validation failed"));
    failing(DEBUG_CONFIG, &["-i", "/no/such/config.yaml"]);
}

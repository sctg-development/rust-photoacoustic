// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Command-line tools that need a configuration file or a running peer: the offline
//! analyser (`standalone`), the JWT generator (`create_token`), the Modbus probe
//! (`modbus_client`) and the PID tuner (`pid_tuner`, simulated regulator).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const STANDALONE: &str = env!("CARGO_BIN_EXE_standalone");
const CREATE_TOKEN: &str = env!("CARGO_BIN_EXE_create_token");
const MODBUS_CLIENT: &str = env!("CARGO_BIN_EXE_modbus_client");
const PID_TUNER: &str = env!("CARGO_BIN_EXE_pid_tuner");
const NOISE: &str = env!("CARGO_BIN_EXE_noise_generator");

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

fn example_config() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("config.example.yaml")
}

#[test]
fn standalone_analyzer_writes_a_json_result() {
    let d = tempfile::tempdir().unwrap();
    let wav = d.path().join("mock.wav");
    ok(NOISE, &["-o", s(&wav), "-d", "2", "--noise-type", "mock"]);
    let json = d.path().join("result.json");
    ok(
        STANDALONE,
        &[
            "--input-file",
            s(&wav),
            "--frequency",
            "2000",
            "--bandwidth",
            "100",
            "--frame-size",
            "2048",
            "--averages",
            "3",
            "--output",
            s(&json),
        ],
    );
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(json).unwrap()).unwrap();
    assert!(v.is_object() || v.is_array(), "{v}");
    failing(STANDALONE, &["--input-file", "/no/such.wav"]);
}

#[test]
fn token_generator_issues_signed_tokens() {
    let cfg = example_config();
    for alg in ["RS256", "HS256"] {
        let out = ok(
            CREATE_TOKEN,
            &[
                "-c",
                s(&cfg),
                "-a",
                alg,
                "-u",
                "administrator",
                "-i",
                "LaserSmartClient",
                "-d",
                "3600",
                "-q",
            ],
        );
        let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
        assert_eq!(
            token.split('.').count(),
            3,
            "{alg}: a JWT has three parts: {token}"
        );
    }
    // Not quiet: explanatory output around the token.
    ok(
        CREATE_TOKEN,
        &[
            "-c",
            s(&cfg),
            "-u",
            "administrator",
            "-i",
            "LaserSmartClient",
        ],
    );
    failing(
        CREATE_TOKEN,
        &["-c", s(&cfg), "-u", "nobody", "-i", "LaserSmartClient"],
    );
    failing(
        CREATE_TOKEN,
        &["-c", s(&cfg), "-u", "administrator", "-i", "NoSuchClient"],
    );
    failing(
        CREATE_TOKEN,
        &[
            "-c",
            "/no/such.yaml",
            "-u",
            "administrator",
            "-i",
            "LaserSmartClient",
        ],
    );
}

#[test]
fn modbus_probe_reports_an_unreachable_server() {
    // Port 1 is never listening: the probe must fail rather than print bogus registers.
    failing(
        MODBUS_CLIENT,
        &["--address", "127.0.0.1", "--port", "1", "--quantity", "2"],
    );
}

#[test]
fn pid_tuner_tunes_a_simulated_regulator_and_writes_a_report() {
    let d = tempfile::tempdir().unwrap();
    // The example ships with thermal regulation disabled: enable it in a private copy.
    // Git may check the file out with CRLF line endings (Windows): the markers below use \n.
    let example = std::fs::read_to_string(example_config())
        .unwrap()
        .replace("\r\n", "\n");
    let marker = "# Enable thermal regulation system\n  enabled: false";
    assert!(example.contains(marker), "example config layout changed");
    let cfg = d.path().join("config.yaml");
    std::fs::write(
        &cfg,
        example.replace(
            marker,
            "# Enable thermal regulation system\n  enabled: true",
        ),
    )
    .unwrap();
    for method in ["ziegler-nichols", "cohen-coon"] {
        let report = d.path().join(format!("{method}.html"));
        ok(
            PID_TUNER,
            &[
                "-c",
                s(&cfg),
                "-r",
                "mock_cell_temperature",
                "-m",
                method,
                "-s",
                "2.0",
                "-d",
                "8",
                "-o",
                s(&report),
            ],
        );
        let html = std::fs::read_to_string(&report).unwrap();
        assert!(
            html.contains("<html") || html.contains("<!DOCTYPE"),
            "{method}: html report"
        );
    }
    failing(
        PID_TUNER,
        &["-c", s(&cfg), "-r", "mock_cell_temperature", "-m", "manual"],
    );
    failing(PID_TUNER, &["-c", s(&cfg), "-r", "no_such_regulator"]);
    failing(
        PID_TUNER,
        &["-c", "/no/such.yaml", "-r", "mock_cell_temperature"],
    );
}

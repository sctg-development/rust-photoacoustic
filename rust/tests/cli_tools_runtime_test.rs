// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Command-line tools that need a configuration file or a running peer: the offline
//! analyser (`standalone`), the JWT generator (`create_token`), the Modbus probe
//! (`modbus_client`) and the PID tuner (`pid_tuner`, simulated regulator).
//!
//! The real programs are started, as an operator would do: their options, their exit code and the
//! files they write are part of the test. A script relies on the exit code, so each failure is
//! tested too: an error printed with a success code would go unnoticed.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

// Cargo builds these programs before the test and gives their paths.
const STANDALONE: &str = env!("CARGO_BIN_EXE_standalone");
const CREATE_TOKEN: &str = env!("CARGO_BIN_EXE_create_token");
const MODBUS_CLIENT: &str = env!("CARGO_BIN_EXE_modbus_client");
const PID_TUNER: &str = env!("CARGO_BIN_EXE_pid_tuner");
const NOISE: &str = env!("CARGO_BIN_EXE_noise_generator");

/// Start a program and wait for its end, whatever its result.
///
/// ### Parameters
///
/// * `bin` - Path of the program
/// * `args` - Its options, one per item: no shell reads them, so nothing has to be quoted
fn run(bin: &str, args: &[&str]) -> Output {
    Command::new(bin)
        .args(args)
        .output()
        .expect("binary must start")
}

/// Start a program that must succeed.
///
/// Its messages are shown otherwise: the exit code alone would not explain the failure.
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

/// Start a program that must report an error through its exit code.
fn failing(bin: &str, args: &[&str]) {
    assert!(
        !run(bin, args).status.success(),
        "{bin} {args:?} should have failed"
    );
}

/// Path as an option of a command line. The temporary folders used here are always valid text.
fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// Path of the configuration used by the tests
///
/// Example shipped with the program. The configuration of the developer is never read: it holds
/// real secrets, and it differs from one computer to the next.
fn example_config() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("config.example.yaml")
}

/// The result must come from the file.
///
/// Regression: the program used to write 2000 Hz, 0.05 and "50 ppm of water vapour" for any file,
/// even an empty one.
#[test]
fn standalone_analyzer_measures_the_line_of_a_file() {
    let d = tempfile::tempdir().unwrap();
    let wav = d.path().join("cell.wav");
    // A cell with its two microphones in opposition and an amplitude of 0.4 on each of them. The
    // drift of the temperature is removed, as it moves the line.
    #[rustfmt::skip]
    ok(NOISE, &[
        "-o", s(&wav), "-d", "3", "--noise-type", "helmholtz", "-a", "0.05",
        "--signal-amplitude", "0.4", "--laser-modulation-depth", "1.0",
        "--phase-opposition-degrees", "180", "--temperature-drift-factor", "0",
    ]);
    let measured = |expected_frequency: &str| -> (f64, f64) {
        let json = d.path().join("result.json");
        #[rustfmt::skip]
        ok(STANDALONE, &[
            "--input-file", s(&wav), "--frequency", expected_frequency, "--bandwidth", "100",
            "--frame-size", "4096", "--averages", "10", "--output", s(&json),
        ]);
        let text = std::fs::read_to_string(json).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        // Without a calibration, a concentration could only be invented.
        assert!(v.get("concentration").is_none(), "{v}");
        let value = |name: &str| v[name].as_f64().unwrap();
        (value("frequency"), value("amplitude"))
    };
    // A line of this spectrum is 12 Hz wide. The difference doubles the amplitude; the filter and
    // the position of the frequency between two lines take a part of it.
    // A tolerance on the exact values would only test the noise generator again.
    let (frequency, amplitude) = measured("2000");
    assert!((frequency - 2000.0).abs() < 12.0, "{frequency}");
    assert!((0.5..0.85).contains(&amplitude), "{amplitude}");
    // Where nothing is emitted, only the noise is left.
    let (_, noise) = measured("3000");
    assert!(noise < 0.02 * amplitude, "{noise}");
    failing(STANDALONE, &["--input-file", "/no/such.wav"]);
}

/// Both algorithms accepted by the server must be available, and nothing is signed for a user or a
/// client that the configuration does not know.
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
        // Quiet mode prints the token alone, for a script that stores it in a variable.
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
    // A token for an unknown user would be accepted by a server that only checks the signature.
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

/// A server that refuses the request is not an answer.
///
/// Regression: the refusal was printed as if it were the content of the registers, with a success
/// code.
#[test]
fn modbus_probe_reports_a_refusal_of_the_server() {
    use std::io::{Read, Write};
    // The smallest possible server: a real one would answer to this valid request. The system chooses
    // the port, so that two tests can run at the same time.
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port().to_string();
    let answering = std::thread::spawn(move || {
        let (mut client, _) = server.accept().unwrap();
        // A request to read registers always has this size.
        let mut request = [0u8; 12];
        client.read_exact(&mut request).unwrap();
        // Same transaction and unit as the request, then function 4 with the error bit and the
        // code 2: "this address does not exist".
        let [t0, t1, .., unit] = request[..7] else {
            unreachable!()
        };
        client
            .write_all(&[t0, t1, 0, 0, 0, 3, unit, 0x84, 2])
            .unwrap();
    });
    let out = run(
        MODBUS_CLIENT,
        &["--address", "127.0.0.1", "--port", &port, "--quantity", "2"],
    );
    answering.join().unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("Raw register values"));
}

/// Without an answer, the probe must stop with an error and not wait forever.
#[test]
fn modbus_probe_reports_an_unreachable_server() {
    // Port 1 is never listening: the probe must fail rather than print bogus registers.
    failing(
        MODBUS_CLIENT,
        &["--address", "127.0.0.1", "--port", "1", "--quantity", "2"],
    );
}

/// Both methods must work on the simulated cell, which is the default and the only safe choice.
///
/// The recording is far too short for good parameters: only the path from the command line to the
/// report is tested here. The calculation has its own tests, next to it.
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
                // The strongest power: a weaker one changes the temperature by less than half a
                // degree in eight seconds, which the tool refuses to analyze.
                "-s",
                "8.0",
                "-d",
                "8",
                "-o",
                s(&report),
            ],
        );
        // The report is opened by a browser, which shows an empty page if it is not HTML.
        let html = std::fs::read_to_string(&report).unwrap();
        assert!(
            html.contains("<html") || html.contains("<!DOCTYPE"),
            "{method}: html report"
        );
    }
    // The manual method is announced but does not exist yet.
    failing(
        PID_TUNER,
        &["-c", s(&cfg), "-r", "mock_cell_temperature", "-m", "manual"],
    );
    // The real regulator of the example must be refused without an explicit option: the test would
    // heat it without any regulation.
    failing(PID_TUNER, &["-c", s(&cfg), "-r", "sample_temperature"]);
    failing(PID_TUNER, &["-c", s(&cfg), "-r", "no_such_regulator"]);
    failing(
        PID_TUNER,
        &["-c", "/no/such.yaml", "-r", "mock_cell_temperature"],
    );
}

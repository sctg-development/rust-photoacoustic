// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! The informational entry points of the main `rust_photoacoustic` binary, plus the Redis
//! viewer's failure path. They run without audio hardware, a network or a Redis server, so
//! they can run on any CI runner.
//!
//! `--input-file` and `--server` are deliberately not run here: the main binary keeps
//! running as a daemon after start-up, so they belong to a start/stop test with a timeout.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const MAIN: &str = env!("CARGO_BIN_EXE_rust_photoacoustic");
const REDIS_VIEWER: &str = env!("CARGO_BIN_EXE_redis_viewer");

fn run(bin: &str, args: &[&str]) -> Output {
    Command::new(bin)
        .args(args)
        .output()
        .expect("binary must start")
}

fn ok(args: &[&str]) -> String {
    let out = run(MAIN, args);
    assert!(
        out.status.success(),
        "{args:?} failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn example_config() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("config.example.yaml")
}

#[test]
fn version_and_build_information() {
    assert!(ok(&["--show-version"]).contains(env!("CARGO_PKG_VERSION")));
    assert!(!ok(&["--build-info"]).trim().is_empty());
    assert!(!ok(&["--get-version-hash"]).trim().is_empty());
    assert!(!ok(&["--show-license-notice"]).trim().is_empty());
}

#[test]
fn schema_demo_config_and_openapi_are_valid_json_or_yaml() {
    let schema: serde_json::Value = serde_json::from_str(&ok(&["--show-config-schema"])).unwrap();
    assert!(schema.is_object());
    let openapi: serde_json::Value = serde_json::from_str(&ok(&["--get-openapi-json"])).unwrap();
    assert!(
        openapi.get("paths").is_some(),
        "OpenAPI document lists paths"
    );
    let demo = ok(&["--get-demo-config"]);
    assert!(
        demo.contains("visualization"),
        "demo config mentions its sections"
    );
}

#[test]
fn config_validation_reports_through_the_exit_status() {
    let example = example_config();
    ok(&["--validate-config", example.to_str().unwrap()]);

    let d = tempfile::tempdir().unwrap();
    let bad = d.path().join("bad.yaml");
    std::fs::write(&bad, "visualization: [not valid").unwrap();
    assert!(!run(MAIN, &["--validate-config", bad.to_str().unwrap()])
        .status
        .success());
    assert!(!run(MAIN, &["--validate-config", "/no/such.yaml"])
        .status
        .success());
}

#[test]
fn redis_viewer_fails_cleanly_when_redis_is_unreachable() {
    let out = run(REDIS_VIEWER, &["-c", "redis://127.0.0.1:1", "-l", "1"]);
    assert!(!out.status.success());
    let out = run(
        REDIS_VIEWER,
        &[
            "-c",
            "redis://127.0.0.1:1",
            "-m",
            "subscribe",
            "--channel",
            "x",
        ],
    );
    assert!(!out.status.success());
}

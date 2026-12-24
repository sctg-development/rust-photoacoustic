// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Gives `memory.x` to the linker, and the commit of the source to the program.

use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    // The linker only looks in the folders that it is given: a copy in the output folder is the
    // usual way, and it works wherever the build is started from.
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    fs::copy("memory.x", out.join("memory.x")).expect("memory.x is readable");
    println!("cargo:rustc-link-search={}", out.display());
    println!("cargo:rerun-if-changed=memory.x");

    // The answer to `Info` tells which source is in a board found on a shelf. Zero means that
    // the source came without git (an archive), which must not prevent the build.
    let commit = Command::new("git")
        .args(["rev-parse", "--short=8", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.trim().chars().take(8).collect::<String>())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "0".into());
    println!("cargo:rustc-env=LASER_DRIVER_COMMIT={commit}");
    // Without these two lines a new commit would keep the old number.
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/logs/HEAD");
}

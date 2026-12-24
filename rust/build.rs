// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Build script: prepares everything that must exist before the crate is compiled
//!
//! The program is delivered as one binary that contains its web console, its API documentation, its
//! default certificate and its license notice. The source code includes these files at compile
//! time, so a missing one is a compilation error. This script creates them:
//!
//! * `license_notice.rs` in `OUT_DIR`, included by `main.rs`;
//! * `resources/cert.pem` and `cert.key`, a self-signed pair for development;
//! * `../web/dist` and `resources/rapidoc_helper/dist`, built with npm;
//! * the `GIT_COMMIT_*` and `BUILD_*` variables, read by `build_info.rs`.
//!
//! Cargo hides the output of a build script that succeeds. The messages are therefore printed as
//! `cargo:warning=`: most of them are progress reports and not problems.

use anyhow::Context;
use anyhow::Result;
use cargo_metadata::{MetadataCommand, Package};
use serde::Deserialize;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::str;
use std::time::{SystemTime, UNIX_EPOCH};

/// What the license notice says about one dependency
///
/// Many open source licenses require the name of the authors and the license to be given with the
/// program.
#[derive(Debug, Serialize)]
struct PackageInfo {
    name: String,
    /// License expression as written in the manifest of the crate, such as "MIT OR Apache-2.0"
    license: Option<String>,
    /// The same, cut into single identifiers, to list each license text once
    licenses: Vec<String>,
    authors: Vec<String>,
    repository: Option<String>,
    version: String,
}

/// Cut a license expression into its identifiers
///
/// "Apache-2.0 WITH LLVM-exception" gives two identifiers: the exception has its own text, and so
/// its own link in the notice. The operators AND, OR and WITH are not licenses and are left out.
///
/// ### Parameters
///
/// * `license` - SPDX expression, or the older form with a slash such as "MIT/Apache-2.0"
fn split_license(license: &str) -> Vec<String> {
    // SPDX identifiers: letters, numbers, -, ., + (ex: Apache-2.0, LGPL-2.1-or-later, MIT)
    let re = regex::Regex::new(r"[A-Za-z0-9\.\-\+]+").unwrap();
    re.find_iter(license)
        .map(|m| m.as_str().to_string())
        .filter(|id| {
            let upper = id.to_ascii_uppercase();
            upper != "AND" && upper != "OR" && upper != "WITH"
        })
        .collect()
}

/// Get information about the packages in the current Cargo project
///
/// The list comes from `cargo metadata`, thus from the resolved dependencies: indirect ones are
/// included, and the notice cannot be forgotten when a dependency is added.
///
/// ### Errors
///
/// `cargo metadata` failed, for instance without network when a dependency is not downloaded yet.
fn get_packages_info() -> Result<Vec<PackageInfo>> {
    // Use cargo_metadata to get package information
    let metadata = MetadataCommand::new()
        .exec()
        .context("Failed to execute cargo metadata")?;

    let mut packages_info = Vec::new();

    for package in metadata.packages {
        let info = PackageInfo {
            name: package.name.to_string(),
            license: package.license.clone(),
            licenses: package
                .license
                .as_ref()
                .map(|l| split_license(l))
                .unwrap_or_else(|| vec![]),
            authors: package.authors,
            version: package.version.to_string(),
            repository: package.repository.clone(),
        };
        packages_info.push(info);
    }

    Ok(packages_info)
}

/// Generates a rust file in the OUT_DIR
/// this files contains a constant with a string showing a license notice
/// This license notice is like:
/// ```text
/// This software is licensed under the SCTG Development Non-Commercial License v2.0.
/// For more information, see the LICENSE.md file in the root of this project.
/// (c) Ronan LE MEILLAT, SCTG Development
/// ---
/// This software contains Open Source Software (OSS) components.
/// - [crate_name] ([crate_version]) - [crate_license] - [crate_authors]
/// - [crate_name] ([crate_version]) - [crate_license] - [crate_authors]
/// ---
/// You can find the full text of the licenses used by the dependencies at the following URL:
/// - MIT: https://opensource.org/license/mit/
/// - Apache-2.0: https://opensource.org/license/apache-2-0/
/// ...
/// ```
///
/// ### Errors
///
/// The dependencies cannot be listed, or the file cannot be written.
fn generate_license_notice() -> Result<()> {
    // Get package information
    let packages_info = get_packages_info()?;

    // Create the license notice string
    let mut notice = String::new();
    let mut oss_licenses: Vec<String> = vec![];
    notice.push_str(
        "This software is licensed under the SCTG Development Non-Commercial License v2.0.\n",
    );
    notice.push_str("For more information, see the LICENSE.md file in the root of this project.\n");
    notice.push_str("© Ronan LE MEILLAT, SCTG Development\n");
    notice.push_str("---\n");
    notice.push_str("This software contains Open Source Software (OSS) components:\n");

    for package in packages_info {
        let authors = package.authors.join(", ");
        let license = package.license.unwrap_or_else(|| "Unknown".to_string());
        notice.push_str(&format!(
            "- {} ({}) - {} - {} - {}\n",
            package.name,
            package.version,
            license,
            authors,
            package
                .repository
                .unwrap_or_else(|| "No repository".to_string())
        ));
        oss_licenses.extend(package.licenses.iter().cloned());
    }

    // Remove duplicates from the licenses
    let oss_licenses: Vec<String> = oss_licenses
        .into_iter()
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();

    notice.push_str("---\n");
    notice.push_str("You can find the full text of the licenses used by the dependencies at the following URLs:\n");
    // A license that is not in this table is still named, without its link. Add it here when
    // "Unknown license URL" shows in the notice.
    for license in oss_licenses {
        match license.as_str() {
            "0BSD" => notice.push_str("- 0BSD: https://opensource.org/license/0bsd/\n"),
            "AGPL-3.0-only" => {
                notice.push_str("- AGPL-3.0-only: https://www.gnu.org/licenses/agpl-3.0.en.html\n")
            }
            "Apache-2.0" => {
                notice.push_str("- Apache-2.0: https://opensource.org/license/apache-2-0/\n")
            }
            "BSD-2-Clause" => {
                notice.push_str("- BSD-2-Clause: https://opensource.org/license/bsd-2-clause/\n")
            }
            "BSD-3-Clause" => {
                notice.push_str("- BSD-3-Clause: https://opensource.org/license/bsd-3-clause/\n")
            }
            "BSL-1.0" => notice.push_str("- BSL-1.0: https://opensource.org/license/bsl-1-0/\n"),
            "CC0-1.0" => {
                notice.push_str("- CC0-1.0: https://creativecommons.org/publicdomain/zero/1.0/\n")
            }
            "CDLA-Permissive-2.0" => {
                notice.push_str("- CDLA-Permissive-2.0: https://cdla.io/permissive-2-0/\n")
            }
            "ISC" => notice.push_str("- ISC: https://opensource.org/license/isc/\n"),
            "LGPL-2.1-or-later" => notice.push_str(
                "- LGPL-2.1-or-later: https://www.gnu.org/licenses/old-licenses/lgpl-2.1.en.html\n",
            ),
            "LLVM-exception" => {
                notice.push_str("- LLVM-exception: https://spdx.org/licenses/LLVM-exception.html\n")
            }
            "MIT" => notice.push_str("- MIT: https://opensource.org/license/mit/\n"),
            "MIT-0" => notice.push_str("- MIT-0: https://opensource.org/license/mit-0/\n"),
            "OpenSSL" => {
                notice.push_str("- OpenSSL: https://www.openssl.org/source/license.html\n")
            }
            "Unlicense" => notice.push_str("- Unlicense: https://unlicense.org/\n"),
            "Unicode-3.0" => {
                notice.push_str("- Unicode-3.0: https://opensource.org/license/unicode-3-0/\n")
            }
            "Zlib" => notice.push_str("- Zlib: https://opensource.org/license/zlib/\n"),
            _ => notice.push_str(&format!("- {}: Unknown license URL\n", license)),
        }
    }
    notice.push_str("---\n");
    notice.push_str("Please note that this software is an original work and does not constitute a derivative work of any of its dependencies.\n");
    // Write the notice to a file in OUT_DIR
    let out_dir = env::var("OUT_DIR")?;
    let file_path = PathBuf::from(out_dir).join("license_notice.rs");
    let mut file = File::create(file_path)?;
    writeln!(file, "pub const LICENSE_NOTICE: &str = r#\"{}\"#;", notice)?;

    Ok(())
}

/// Run generate_license_notice only if the Cargo.lock file has changed
///
/// Listing the dependencies is slow, and only a change of `Cargo.lock` can change the result. The
/// hash of this file is kept beside the notice in `OUT_DIR`, so both disappear together after a
/// `cargo clean`.
///
/// ### Returns
///
/// True if the notice was written, false if it was already up to date or if there is no
/// `Cargo.lock`.
///
/// ### Errors
///
/// A file cannot be read or written, or the notice cannot be generated.
fn run_generate_license_notice_if_needed() -> Result<bool> {
    // Get the path to the Cargo.lock file
    let cargo_lock_path = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join("Cargo.lock");

    // Check if the Cargo.lock file exists
    if !cargo_lock_path.exists() {
        return Ok(false);
    }

    // Read the contents of the Cargo.lock file
    let cargo_lock_content = fs::read_to_string(&cargo_lock_path)?;

    // Calculate a hash of the Cargo.lock content
    let mut hasher = Sha256::new();
    hasher.update(cargo_lock_content.as_bytes());
    let hash = format!("{:?}", hex::encode(hasher.finalize()).to_lowercase());

    // Get the path to the stored hash file
    let hash_file_path = PathBuf::from(env::var("OUT_DIR")?).join("cargo_lock_hash.txt");

    // Check if the hash file exists and read its content
    let mut previous_hash = String::new();
    if hash_file_path.exists() {
        previous_hash = fs::read_to_string(&hash_file_path)?;
    }

    // Compare the hashes
    if previous_hash.trim() == hash.trim() {
        println!("cargo:warning=No changes in Cargo.lock, skipping license notice generation");
        return Ok(false);
    }

    // Run the function to generate the license notice
    let _ = generate_license_notice()?;

    // After the notice and not before: a failure must be tried again at the next build.
    // Write the new hash to the hash file
    fs::write(&hash_file_path, hash)?;

    println!("cargo:warning=License notice generated successfully");
    Ok(true)
}

/// Tell whether a source file was modified after the last web build
///
/// npm takes a long time, so it must not run at each compilation of the Rust code. The dates are
/// compared to the second.
///
/// ### Parameters
///
/// * `dist_path` - Folder of the built files
/// * `src_paths` - Files and folders to watch; those that do not exist are ignored
///
/// ### Limit
///
/// A deleted source file leaves no date behind it: delete the `dist` folder to force a build.
fn is_web_source_newer_than_dist(dist_path: &PathBuf, src_paths: &[PathBuf]) -> bool {
    // Get the most recent modification date of files in dist
    // Without any file in dist, it counts as one day old: only sources modified since then start a
    // build. The callers test the absence of the folder separately.
    let dist_latest_mod = get_latest_modification_time(dist_path).unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 86400
    });

    let src_paths: Vec<PathBuf> = src_paths.iter().map(|p| p.to_path_buf()).collect();
    for path in &src_paths {
        if let Some(mod_time) = get_latest_modification_time(path) {
            if mod_time > dist_latest_mod {
                println!("cargo:warning=Modified file detected: {:?}", path);
                return true;
            }
        }
    }

    false
}

/// Get the most recent modification date in a directory (recursively) or of a single file
///
/// ### Returns
///
/// Seconds since 1970. `None` when the path does not exist, holds no file, or cannot be read: an
/// unreadable file must not stop the build.
fn get_latest_modification_time(path: &PathBuf) -> Option<u64> {
    if !path.exists() {
        return None;
    }

    let mut latest = 0;

    if path.is_file() {
        if let Ok(metadata) = fs::metadata(path) {
            if let Ok(modified) = metadata.modified() {
                if let Ok(since_epoch) = modified.duration_since(UNIX_EPOCH) {
                    return Some(since_epoch.as_secs());
                }
            }
        }
        return None;
    }

    // Recursive function to walk through directories
    fn visit_dir(dir: &PathBuf, latest: &mut u64) {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    if let Ok(metadata) = fs::metadata(&path) {
                        if let Ok(modified) = metadata.modified() {
                            if let Ok(since_epoch) = modified.duration_since(UNIX_EPOCH) {
                                let secs = since_epoch.as_secs();
                                if secs > *latest {
                                    *latest = secs;
                                }
                            }
                        }
                    }
                } else if path.is_dir() {
                    visit_dir(&path, latest);
                }
            }
        }
    }

    visit_dir(path, &mut latest);

    if latest > 0 {
        Some(latest)
    } else {
        None
    }
}

/// The part of `package.json` that this script reads and writes
///
/// The file is written again from this structure when the version changes. A field that is not
/// listed here would be lost: add it here before using it in `../web/package.json`.
#[derive(Debug, Serialize, Deserialize)]
pub struct PackageJson {
    name: String,
    private: Option<bool>,
    version: String,
    // `type` is a keyword in Rust.
    #[serde(rename = "type")]
    type_: Option<String>,
    /// Commands of `npm run`, searched by [`determine_build_command`]
    scripts: HashMap<String, String>,
    dependencies: HashMap<String, String>,
    #[serde(rename = "devDependencies")]
    dev_dependencies: HashMap<String, String>,
}

impl PackageJson {
    /// Create an empty description, without name nor version.
    pub fn new() -> Self {
        Self {
            name: String::new(),
            private: None,
            version: String::new(),
            type_: None,
            scripts: HashMap::new(),
            dependencies: HashMap::new(),
            dev_dependencies: HashMap::new(),
        }
    }

    /// Replace the version; the caller writes the file.
    pub fn set_version(&mut self, version: &str) {
        self.version = version.to_string();
    }
}

/// Smallest description of a private web project, with the version that npm gives to a project that
/// is never published.
impl Default for PackageJson {
    fn default() -> Self {
        Self {
            name: "webconsole".to_string(),
            private: Some(true),
            version: "0.0.0".to_string(),
            type_: Some("module".to_string()),
            scripts: HashMap::new(),
            dependencies: HashMap::new(),
            dev_dependencies: HashMap::new(),
        }
    }
}

/// Creation of a self-signed certificate
///
/// A build script cannot use the crate that it prepares, so this code is written here.
mod certificate_utils {
    use anyhow::{Context, Result};
    use rcgen::string::Ia5String;
    use rcgen::{CertificateParams, DnType, DnValue, IsCa, KeyPair, KeyUsagePurpose, SanType};
    use std::fs::{self, File};
    use std::io::Write;
    use std::path::Path;

    /// Create a certificate and its private key, both as PEM files
    ///
    /// ### Parameters
    ///
    /// * `days` - Validity from now
    /// * `cert_path`, `key_path` - Files to write; existing ones are replaced
    /// * `common_name` - Name of the server
    /// * `alt_names` - Names and addresses by which the server is reached. Browsers check this list
    ///   and not the common name. `None` adds the local computer
    ///
    /// ### Errors
    ///
    /// The files cannot be written, or the certificate cannot be generated.
    ///
    /// ### Panics
    ///
    /// When a name holds characters that a certificate does not allow, or when no key can be
    /// generated.
    pub fn create_self_signed_cert(
        days: u32,
        cert_path: &str,
        key_path: &str,
        common_name: &str,
        alt_names: Option<Vec<String>>,
    ) -> Result<()> {
        // Create directory if it doesn't exist
        if let Some(parent) = Path::new(cert_path).parent() {
            fs::create_dir_all(parent)?;
        }
        if let Some(parent) = Path::new(key_path).parent() {
            fs::create_dir_all(parent)?;
        }

        // Set up certificate parameters
        let mut params = CertificateParams::new(vec![String::from(common_name)])?;
        params.not_before = time::OffsetDateTime::now_utc();
        params.not_after = time::OffsetDateTime::now_utc() + time::Duration::days(days as i64);
        params
            .distinguished_name
            .push(DnType::CommonName, DnValue::from(common_name));

        // Add Subject Alternative Names if provided
        if let Some(names) = alt_names {
            for name in names {
                // A client that connects to an address only accepts an entry of the type "address".
                if name.parse::<std::net::IpAddr>().is_ok() {
                    params
                        .subject_alt_names
                        .push(SanType::IpAddress(name.parse().unwrap()));
                } else {
                    params
                        .subject_alt_names
                        .push(SanType::DnsName(Ia5String::try_from(name).unwrap()));
                }
            }
        } else {
            // Default SAN entries
            params
                .subject_alt_names
                .push(SanType::DnsName(Ia5String::try_from("localhost").unwrap()));
            params
                .subject_alt_names
                .push(SanType::IpAddress("127.0.0.1".parse().unwrap()));
            params
                .subject_alt_names
                .push(SanType::IpAddress("::1".parse().unwrap()));
        }

        // Not an authority: somebody who trusts this certificate must not trust others signed with
        // its key.
        params.is_ca = IsCa::NoCa;

        // Set key usage
        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyEncipherment,
        ];

        let key_pair = KeyPair::generate().unwrap();
        let cert = params
            .self_signed(&key_pair)
            .context("Failed to generate certificate")?;

        // Get the certificate and private key in PEM format
        let cert_pem = cert.pem();
        let key_pem = key_pair.serialize_pem();

        // Write certificate to file
        let mut cert_file = File::create(cert_path).context("Failed to create certificate file")?;
        cert_file
            .write_all(cert_pem.as_bytes())
            .context("Failed to write certificate to file")?;

        // Write private key to file
        let mut key_file = File::create(key_path).context("Failed to create key file")?;
        key_file
            .write_all(key_pem.as_bytes())
            .context("Failed to write key to file")?;

        Ok(())
    }
}

/// Create the development certificate, unless both files already exist
///
/// The source code includes the two files, so it does not compile without them. A certificate
/// placed there by the user is kept. If only one file is missing both are replaced, because a
/// certificate is useless with the key of another one.
///
/// The key is in every copy of the binary built here: an instrument in service needs its own pair,
/// given in its configuration.
///
/// ### Errors
///
/// The files cannot be created.
fn create_certificate_files_if_needed() -> Result<()> {
    let cert_path = "resources/cert.pem";
    let key_path = "resources/cert.key";

    // Check if both certificate files already exist
    let cert_exists = std::path::Path::new(cert_path).exists();
    let key_exists = std::path::Path::new(key_path).exists();

    if cert_exists && key_exists {
        println!("cargo:warning=Certificate and key files already exist, skipping generation");
        return Ok(());
    }

    println!("cargo:warning=Generating self-signed certificate for development");

    // Create resources directory if it doesn't exist
    let resources_dir = std::path::Path::new("resources");
    if !resources_dir.exists() {
        std::fs::create_dir_all(resources_dir)?;
    }

    // Use the utility function to create the certificates
    certificate_utils::create_self_signed_cert(
        365, // Valid for 365 days
        cert_path,
        key_path,
        "rust-photoacoustic.local",
        Some(vec![
            "localhost".to_string(),
            "127.0.0.1".to_string(),
            "::1".to_string(),
        ]),
    )?;

    println!("cargo:warning=Self-signed certificate and key generated successfully");
    Ok(())
}

/// Build a Node.js project at the specified path
///
/// This function handles the complete build process for a Node.js project:
/// - Installs npm dependencies
/// - Runs the build command
/// - Validates that the build completed successfully
///
/// ### Arguments
///
/// * `project_path` - The path to the Node.js project directory (should contain package.json)
///
/// ### Returns
///
/// * `Ok(())` if the build completed successfully
/// * `Err(anyhow::Error)` if any step of the build process failed
fn build_node_project(project_path: PathBuf) -> Result<()> {
    build_node_project_with_env(project_path, None)
}

/// Same as [`build_node_project`], with environment variables for npm
///
/// ### Parameters
///
/// * `project_path` - Folder that contains `package.json`
/// * `env_vars` - Names and values added to the environment of both commands
///
/// ### Errors
///
/// No such project, npm absent, or a command that failed. Its whole output is in the message,
/// because Cargo shows nothing else.
fn build_node_project_with_env(
    project_path: PathBuf,
    env_vars: Option<Vec<(&str, &str)>>,
) -> Result<()> {
    // Validate that the project path exists and contains package.json
    if !project_path.exists() {
        return Err(anyhow::anyhow!(
            "Project path does not exist: {}",
            project_path.display()
        ));
    }

    let package_json_path = project_path.join("package.json");
    if !package_json_path.exists() {
        return Err(anyhow::anyhow!(
            "No package.json found at: {}",
            package_json_path.display()
        ));
    }

    let is_windows = cfg!(target_os = "windows");

    println!(
        "cargo:warning=Building Node.js project at: {}",
        project_path.display()
    );

    // On Windows npm is a script that only the command interpreter can start, hence the two
    // branches. `--force` accepts dependencies whose declared versions disagree.
    println!("cargo:warning=Starting npm install...");
    if is_windows {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "npm install --force"])
            .current_dir(&project_path);
        if let Some(vars) = &env_vars {
            for (key, value) in vars {
                cmd.env(key, value);
            }
        }
        let install_output = cmd.output().with_context(|| {
            format!(
                "Failed to execute npm install in {}",
                project_path.display()
            )
        })?;

        println!(
            "cargo:warning=npm install exit code: {:?}",
            install_output.status.code()
        );
        println!(
            "cargo:warning=npm install stdout: {}",
            str::from_utf8(&install_output.stdout).unwrap_or("")
        );
        println!(
            "cargo:warning=npm install stderr: {}",
            str::from_utf8(&install_output.stderr).unwrap_or("")
        );

        if !install_output.status.success() {
            return Err(anyhow::anyhow!(
                "Failed to install npm dependencies in {}: {}\n{}",
                project_path.display(),
                str::from_utf8(&install_output.stdout).unwrap_or(""),
                str::from_utf8(&install_output.stderr).unwrap_or("")
            ));
        }
    } else {
        let mut cmd = Command::new("npm");
        cmd.args(["install", "--force"]).current_dir(&project_path);
        if let Some(vars) = &env_vars {
            for (key, value) in vars {
                cmd.env(key, value);
            }
        }
        let install_output = cmd.output().with_context(|| {
            format!(
                "Failed to execute npm install in {}",
                project_path.display()
            )
        })?;

        println!(
            "cargo:warning=npm install exit code: {:?}",
            install_output.status.code()
        );
        println!(
            "cargo:warning=npm install stdout: {}",
            str::from_utf8(&install_output.stdout).unwrap_or("")
        );
        println!(
            "cargo:warning=npm install stderr: {}",
            str::from_utf8(&install_output.stderr).unwrap_or("")
        );

        if !install_output.status.success() {
            return Err(anyhow::anyhow!(
                "Failed to install npm dependencies in {}: {}\n{}",
                project_path.display(),
                str::from_utf8(&install_output.stdout).unwrap_or(""),
                str::from_utf8(&install_output.stderr).unwrap_or("")
            ));
        }
    }

    // Determine which build command to use by checking package.json
    let build_command = determine_build_command(&package_json_path)?;
    println!("cargo:warning=Using build command: {}", build_command);

    // Platform-specific npm build
    println!("cargo:warning=Starting npm build...");
    if is_windows {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", &format!("npm run {}", build_command)])
            .current_dir(&project_path);
        if let Some(vars) = &env_vars {
            for (key, value) in vars {
                cmd.env(key, value);
            }
        }
        let build_output = cmd.output().with_context(|| {
            format!("Failed to execute npm build in {}", project_path.display())
        })?;

        println!(
            "cargo:warning=npm build exit code: {:?}",
            build_output.status.code()
        );
        println!(
            "cargo:warning=npm build stdout: {}",
            str::from_utf8(&build_output.stdout).unwrap_or("")
        );
        println!(
            "cargo:warning=npm build stderr: {}",
            str::from_utf8(&build_output.stderr).unwrap_or("")
        );

        if !build_output.status.success() {
            return Err(anyhow::anyhow!(
                "Failed to build Node.js project in {}: {}\n{}",
                project_path.display(),
                str::from_utf8(&build_output.stdout).unwrap_or(""),
                str::from_utf8(&build_output.stderr).unwrap_or("")
            ));
        }
    } else {
        let mut cmd = Command::new("npm");
        cmd.args(["run", &build_command]).current_dir(&project_path);
        if let Some(vars) = &env_vars {
            for (key, value) in vars {
                cmd.env(key, value);
            }
        }
        let build_output = cmd.output().with_context(|| {
            format!("Failed to execute npm build in {}", project_path.display())
        })?;

        println!(
            "cargo:warning=npm build exit code: {:?}",
            build_output.status.code()
        );
        println!(
            "cargo:warning=npm build stdout: {}",
            str::from_utf8(&build_output.stdout).unwrap_or("")
        );
        println!(
            "cargo:warning=npm build stderr: {}",
            str::from_utf8(&build_output.stderr).unwrap_or("")
        );

        if !build_output.status.success() {
            return Err(anyhow::anyhow!(
                "Failed to build Node.js project in {}: {}\n{}",
                project_path.display(),
                str::from_utf8(&build_output.stdout).unwrap_or(""),
                str::from_utf8(&build_output.stderr).unwrap_or("")
            ));
        }
    }

    println!(
        "cargo:warning=Node.js project built successfully at: {}",
        project_path.display()
    );

    Ok(())
}

/// Determine the appropriate build command from package.json
///
/// Checks the scripts section of package.json and returns the first name found among build,
/// compile, dist and build:env. "build" is returned when none exists, so that npm itself reports
/// the missing script.
///
/// ### Errors
///
/// The file cannot be read, or lacks one of the fields of [`PackageJson`].
fn determine_build_command(package_json_path: &PathBuf) -> Result<String> {
    let package_content = fs::read_to_string(package_json_path).with_context(|| {
        format!(
            "Failed to read package.json at {}",
            package_json_path.display()
        )
    })?;

    let package: PackageJson = serde_json::from_str(&package_content).with_context(|| {
        format!(
            "Failed to parse package.json at {}",
            package_json_path.display()
        )
    })?;

    // Priority order for build commands
    let build_commands = ["build", "compile", "dist", "build:env"];

    for command in &build_commands {
        if package.scripts.contains_key(*command) {
            return Ok(command.to_string());
        }
    }

    // If no standard build command is found, default to "build"
    println!(
        "cargo:warning=No standard build command found in package.json, defaulting to 'build'"
    );
    Ok("build".to_string())
}

/// Build the web console, if its sources or its version have changed
///
/// ### Parameters
///
/// * `version_changed` - True when `package.json` just received another version: the console shows
///   it, so it must be built again even if no source changed
///
/// ### Errors
///
/// The npm build failed or gave no `dist` folder. The server embeds this folder: without it the
/// crate cannot be compiled.
fn build_web_console(version_changed: bool) -> Result<()> {
    println!("cargo:warning=build_web_console: Starting function");

    // Checks if dist files already exist to avoid unnecessary rebuilds
    let dist_path = PathBuf::from("../web/dist");
    let web_path = PathBuf::from("../web");

    println!(
        "cargo:warning=build_web_console: dist_path exists: {}",
        dist_path.exists()
    );
    println!(
        "cargo:warning=build_web_console: web_path exists: {}",
        web_path.exists()
    );
    println!(
        "cargo:warning=build_web_console: version_changed: {}",
        version_changed
    );

    // A file that changes the console without being listed here is not noticed. `node_modules` is
    // left out on purpose: npm modifies it at each installation.
    let src_paths = [
        PathBuf::from("../web/src"),
        PathBuf::from("../web/public"),
        PathBuf::from("../web/index.html"),
        PathBuf::from("../web/package.json"),
        PathBuf::from("../web/tsconfig.json"),
        PathBuf::from("../web/vite.config.ts"),
        // Add other files/directories to watch as needed
    ];

    let needs_build = !dist_path.exists() || is_web_source_newer_than_dist(&dist_path, &src_paths);
    println!(
        "cargo:warning=build_web_console: needs_build: {}",
        needs_build
    );

    // If no rebuild is needed, exit early
    if !needs_build && !version_changed {
        // The server answers this address itself, from its configuration. A file of the same name
        // would carry the settings of the computer that made the build.
        delete_dist_file(&dist_path, "generix.json")?;
        println!("cargo:warning=No changes detected in webconsole files, skipping build");
        return Ok(());
    }

    println!("cargo:warning=build_web_console: Calling build_node_project");

    // Use the new build_node_project function
    match build_node_project(web_path) {
        Ok(()) => {
            // Same reason as above.
            delete_dist_file(&dist_path, "generix.json")?;
            // If the build was successful, print a success message
            println!("cargo:warning=build_web_console: build_node_project completed successfully")
        }
        Err(e) => {
            println!(
                "cargo:warning=build_web_console: build_node_project failed: {}",
                e
            );
            return Err(e);
        }
    }

    // Verify the dist folder was created
    println!("cargo:warning=build_web_console: Checking if dist directory was created");
    if !dist_path.exists() {
        return Err(anyhow::anyhow!(
            "Web build completed but dist directory was not created"
        ));
    }

    println!("cargo:warning=Web console built successfully");
    Ok(())
}

/// Delete a file of the built console, if it is there
///
/// ### Parameters
///
/// * `dist_path` - Folder of the built files
/// * `file` - Name of the file in this folder
///
/// ### Errors
///
/// The file exists but cannot be deleted.
fn delete_dist_file(dist_path: &PathBuf, file: &str) -> Result<(), anyhow::Error> {
    let dist_file_path = dist_path.join(file);
    Ok(if dist_file_path.exists() {
        fs::remove_file(&dist_file_path)
            .with_context(|| format!("Failed to remove {}", dist_file_path.display()))?;
        println!(
            "cargo:warning=build_web_console: Removed existing generix.json at {}",
            dist_file_path.display()
        );
    })
}

/// Build the page of the API documentation, if its sources have changed
///
/// It is a separate web project, embedded in the server like the console.
///
/// ### Errors
///
/// The npm build failed or gave no `dist` folder.
fn build_rapidoc() -> Result<()> {
    println!("cargo:warning=build_rapidoc: Starting function");

    // Checks if dist files already exist to avoid unnecessary rebuilds
    let dist_path = PathBuf::from("./resources/rapidoc_helper/dist");
    let web_path = PathBuf::from("./resources/rapidoc_helper");

    println!(
        "cargo:warning=build_rapidoc: dist_path exists: {}",
        dist_path.exists()
    );
    println!(
        "cargo:warning=build_rapidoc: web_path exists: {}",
        web_path.exists()
    );

    // Get the most recent modification date of source files
    let src_paths = [
        PathBuf::from("./resources/rapidoc_helper/package.json"),
        PathBuf::from("./resources/rapidoc_helper/openapi3.ts"),
        PathBuf::from("./resources/rapidoc_helper/webpack.config.cjs"),
        PathBuf::from("./resources/rapidoc_helper/index.ts"),
        PathBuf::from("./resources/rapidoc_helper/index.html"),
        // Add other files/directories to watch as needed
    ];

    let needs_build = !dist_path.exists() || is_web_source_newer_than_dist(&dist_path, &src_paths);
    println!("cargo:warning=build_rapidoc: needs_build: {}", needs_build);

    // If no rebuild is needed, exit early
    if !needs_build {
        println!("cargo:warning=No changes detected in rapidoc files, skipping build");
        return Ok(());
    }

    println!("cargo:warning=build_rapidoc: Calling build_node_project");

    // These variables tell the project that the page will be served under /api/doc/ and not at the
    // root, otherwise its scripts would not be found.
    match build_node_project_with_env(
        web_path,
        Some(vec![
            ("BUILT_BY_BUILD_RS", "true"),
            ("VITE_BASE_PATH", "/api/doc/"),
        ]),
    ) {
        Ok(()) => {
            println!("cargo:warning=build_rapidoc: build_node_project completed successfully")
        }
        Err(e) => {
            println!(
                "cargo:warning=build_rapidoc: build_node_project failed: {}",
                e
            );
            return Err(e);
        }
    }

    // Verify the dist folder was created
    println!("cargo:warning=build_rapidoc: Checking if dist directory was created");
    if !dist_path.exists() {
        return Err(anyhow::anyhow!(
            "Rapidoc build completed but dist directory was not created"
        ));
    }

    println!("cargo:warning=Rapidoc built successfully");
    Ok(())
}

/// Commit information given by the environment
///
/// For the builds that cannot ask Git, such as those of the container images: the caller passes the
/// three values. All three are needed, a partial description would mix two commits.
fn get_git_info_from_env() -> Option<(String, String, String)> {
    let short_hash = std::env::var("GIT_COMMIT_HASH_SHORT").ok()?;
    let full_hash = std::env::var("GIT_COMMIT_HASH_FULL").ok()?;
    let date = std::env::var("GIT_COMMIT_DATE").ok()?;
    Some((short_hash, full_hash, date))
}

/// Extract Git commit information for build metadata
///
/// It lets the user of an instrument say exactly which source code is running.
///
/// ### Returns
///
/// Short hash, full hash and date of the commit. The hashes end with "-dirty" when some files were
/// not committed: this binary cannot be built again from the commit alone.
///
/// ### Errors
///
/// Git is absent, or the sources are not in a repository.
fn get_git_info() -> Result<(String, String, String)> {
    if let Some(info) = get_git_info_from_env() {
        println!("cargo:warning=Using git info from environment variables");
        return Ok(info);
    }

    // Get current commit hash (short)
    let commit_hash_short = Command::new("git")
        .args(&["rev-parse", "--short", "HEAD"])
        .output()
        .context("Failed to execute git rev-parse --short HEAD")?;

    if !commit_hash_short.status.success() {
        if let Some(info) = get_git_info_from_env() {
            return Ok(info);
        }
        return Err(anyhow::anyhow!(
            "Git command failed: {}",
            String::from_utf8_lossy(&commit_hash_short.stderr)
        ));
    }

    // Get current commit hash (full)
    let commit_hash_full = Command::new("git")
        .args(&["rev-parse", "HEAD"])
        .output()
        .context("Failed to execute git rev-parse HEAD")?;

    if !commit_hash_full.status.success() {
        if let Some(info) = get_git_info_from_env() {
            return Ok(info);
        }
        return Err(anyhow::anyhow!(
            "Git command failed: {}",
            String::from_utf8_lossy(&commit_hash_full.stderr)
        ));
    }

    // Get commit date
    let commit_date = Command::new("git")
        .args(&["log", "-1", "--format=%ci"])
        .output()
        .context("Failed to execute git log for commit date")?;

    if !commit_date.status.success() {
        if let Some(info) = get_git_info_from_env() {
            return Ok(info);
        }
        return Err(anyhow::anyhow!(
            "Git command failed: {}",
            String::from_utf8_lossy(&commit_date.stderr)
        ));
    }

    // Check if working directory is dirty
    let git_status = Command::new("git")
        .args(&["status", "--porcelain"])
        .output()
        .context("Failed to execute git status")?;

    let is_dirty = !git_status.stdout.is_empty();

    let short_hash = String::from_utf8_lossy(&commit_hash_short.stdout)
        .trim()
        .to_string();
    let full_hash = String::from_utf8_lossy(&commit_hash_full.stdout)
        .trim()
        .to_string();
    let date = String::from_utf8_lossy(&commit_date.stdout)
        .trim()
        .to_string();

    // Add dirty marker if working directory has uncommitted changes
    let final_short_hash = if is_dirty {
        format!("{}-dirty", short_hash)
    } else {
        short_hash
    };

    let final_full_hash = if is_dirty {
        format!("{}-dirty", full_hash)
    } else {
        full_hash
    };

    Ok((final_short_hash, final_full_hash, date))
}

/// Run every step, in the order in which they depend on each other
///
/// A failure of the two web builds stops the compilation, because their files are embedded. The
/// others only give a warning here: without Git the version shown is "unknown", but a missing
/// certificate or license notice is a compilation error later.
#[tokio::main]
async fn main() {
    // Tells Cargo when to run this script again. These paths start from the folder of the crate,
    // whereas the web console and the Git repository are one level above.
    println!("cargo:rerun-if-changed=web");
    println!("cargo:rerun-if-changed=resources/cert.pem");
    println!("cargo:rerun-if-changed=resources/cert.key");
    // Rerun if .git directory changes (for commit hash updates)
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/refs");
    // Rerun if Cargo.lock changes (to regenerate license notice)
    println!("cargo:rerun-if-changed=Cargo.lock");

    run_generate_license_notice_if_needed();

    // Extract Git information and set environment variables
    match get_git_info() {
        Ok((short_hash, full_hash, commit_date)) => {
            println!("cargo:rustc-env=GIT_COMMIT_HASH_SHORT={}", short_hash);
            println!("cargo:rustc-env=GIT_COMMIT_HASH_FULL={}", full_hash);
            println!("cargo:rustc-env=GIT_COMMIT_DATE={}", commit_date);
            println!("cargo:warning=Git info: {} ({})", short_hash, commit_date);
        }
        Err(e) => {
            println!("cargo:warning=Failed to get Git information: {}", e);
            // Set fallback values
            println!("cargo:rustc-env=GIT_COMMIT_HASH_SHORT=unknown");
            println!("cargo:rustc-env=GIT_COMMIT_HASH_FULL=unknown");
            println!("cargo:rustc-env=GIT_COMMIT_DATE=unknown");
        }
    }

    // Date and compiler, to tell apart two binaries made from the same commit. Cargo does not
    // define `RUSTC_VERSION`: the value is "unknown" unless the caller of the build sets it.
    let build_timestamp = chrono::Utc::now()
        .format("%Y-%m-%d %H:%M:%S UTC")
        .to_string();
    println!("cargo:rustc-env=BUILD_TIMESTAMP={}", build_timestamp);

    // Get Rust compiler version
    let rustc_version = env::var("RUSTC_VERSION").unwrap_or_else(|_| "unknown".to_string());
    println!("cargo:rustc-env=BUILD_RUSTC_VERSION={}", rustc_version);

    // Get target triple
    let target = env::var("TARGET").unwrap_or_else(|_| "unknown".to_string());
    println!("cargo:rustc-env=BUILD_TARGET={}", target);

    // Generate certificate files if they don't exist
    if let Err(e) = create_certificate_files_if_needed() {
        println!("cargo:warning=Failed to generate certificate files: {}", e);
    }

    // Give the console the version of the program. Any problem here is only a warning: the console
    // works with an old number.
    let web_package_path = PathBuf::from("../web/package.json");
    let version_changed = if let Ok(data) = fs::read_to_string(&web_package_path) {
        match serde_json::from_str::<PackageJson>(&data) {
            Ok(mut package) => {
                // Build the path to the file in the temporary directory
                let tmp_dir = env::var("TMP")
                    .or_else(|_| env::var("TEMP"))
                    .or_else(|_| env::var("TMPDIR"))
                    .unwrap_or_else(|_| "/tmp".to_string());
                let mut path = PathBuf::from(tmp_dir);
                path.push("version-1B282C00-C9CC-4C5F-890E-952D88623718.txt");

                // Nothing in this repository writes this file. Without it, the version of the crate
                // applies: this is the usual case.
                let version = fs::read_to_string(&path).unwrap_or_else(|_| {
                    env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string())
                });

                let changed = package.version != version;
                if changed {
                    package.set_version(&version);
                    if let Ok(serialized) = serde_json::to_string_pretty(&package) {
                        if let Err(e) = fs::write(&web_package_path, serialized) {
                            println!(
                                "cargo:warning=Failed to write updated web/package.json: {}",
                                e
                            );
                        }
                    } else {
                        println!("cargo:warning=Failed to serialize updated package.json");
                    }
                }
                changed
            }
            Err(e) => {
                println!("cargo:warning=Failed to parse ../web/package.json: {}", e);
                false
            }
        }
    } else {
        println!("cargo:warning=../web/package.json not found, skipping web console version check");
        false
    };

    // Build the web console
    if let Err(e) = build_web_console(version_changed) {
        eprintln!("cargo:warning=build_web_console failed: {}", e);
        panic!("Failed to build web console: {}", e);
    }
    // Build the rapidoc helper
    if let Err(e) = build_rapidoc() {
        eprintln!("cargo:warning=build_rapidoc failed: {}", e);
        panic!("Failed to build rapidoc helper: {}", e);
    }

    // Extract and print Git information
    match get_git_info() {
        Ok((short_hash, full_hash, date)) => {
            println!("cargo:warning=Current Git short hash: {}", short_hash);
            println!("cargo:warning=Current Git full hash: {}", full_hash);
            println!("cargo:warning=Commit date: {}", date);
        }
        Err(e) => {
            println!("cargo:warning=Failed to get Git info: {}", e);
        }
    }
}

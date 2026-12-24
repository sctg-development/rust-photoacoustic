// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Default secrets, and protection against the published ones
//!
//! The source code, its documentation and `config.example.yaml` are public. Any secret written
//! there is known to everybody: with the example HMAC secret or RSA key, anyone who can reach the
//! server can sign an administrator token without knowing a password.
//!
//! Two rules follow:
//!
//! 1. A secret missing from the configuration is **random**, never a constant. It lives as long as
//!    the process: the sessions and tokens end with a restart, which is the price of not
//!    configuring one.
//! 2. A secret copied from the public example is **replaced** by such a random one when the
//!    configuration is loaded, with a warning. Refusing to start would stop the measurement of an
//!    analyzer already in service, only because its web access is badly configured.

use std::sync::OnceLock;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use rsa::pkcs1::{DecodeRsaPrivateKey, EncodeRsaPrivateKey, EncodeRsaPublicKey, LineEnding};
use rsa::traits::PublicKeyParts;
use rsa::{RsaPrivateKey, RsaPublicKey};

use super::visualization::VisualizationConfig;

/// Size of the generated RSA keys, also the smallest size accepted from a configuration.
///
/// 2048 bits is the minimum required for RS256 by RFC 7518, section 3.3. A longer key would delay
/// the first start by many seconds on the small computers used in the analyzers.
const RSA_BITS: usize = 2048;

/// The example configuration, embedded so that the list of published secrets cannot become stale:
/// whatever is written in that file is refused, without a second list to maintain.
const EXAMPLE_CONFIG: &str = include_str!("../../config.example.yaml");

/// HMAC secrets shown in the documentation or used as default value by the former versions.
const DOCUMENTED_HMAC_SECRETS: [&str; 3] = [
    "my-super-secret-jwt-key-for-photoacoustic-app",
    "your-secure-jwt-secret-key",
    "your-secure-secret-key-min-32-chars",
];

/// Passwords of the default account and of the accounts of the example configuration.
///
/// The passwords are compared, not their hashes: a new hash of the same password has another salt
/// but protects nothing more.
const PUBLISHED_PASSWORDS: [&str; 3] = ["admin123", "password", "123445678"];

/// Secrets found in the `visualization` section of the example configuration.
struct ExampleSecrets {
    hmac_secret: String,
    session_secret: String,
    rs256_private_key: String,
    key: String,
}

/// Read the secrets of the embedded example, once.
///
/// A value that is absent from the example gives an empty string, which matches no real secret.
fn example_secrets() -> &'static ExampleSecrets {
    static EXAMPLE: OnceLock<ExampleSecrets> = OnceLock::new();
    EXAMPLE.get_or_init(|| {
        let yaml: serde_yml::Value = serde_yml::from_str(EXAMPLE_CONFIG).unwrap_or_default();
        let read = |name: &str| {
            yaml.get("visualization")
                .and_then(|section| section.get(name))
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_string()
        };
        ExampleSecrets {
            hmac_secret: read("hmac_secret"),
            session_secret: read("session_secret"),
            rs256_private_key: read("rs256_private_key"),
            key: read("key"),
        }
    })
}

/// Return 32 random bytes, Base64 encoded.
///
/// This is the format Rocket expects for its `secret_key`, and enough entropy for HS256.
fn random_secret() -> String {
    let bytes: [u8; 32] = rand::random();
    STANDARD.encode(bytes)
}

/// Random HMAC secret of this process.
///
/// The value stays the same until the process ends. The configuration is read again when its file
/// changes: a new value at each reading would look like a modification made by the user.
pub fn process_hmac_secret() -> String {
    static SECRET: OnceLock<String> = OnceLock::new();
    SECRET.get_or_init(random_secret).clone()
}

/// Random key of the session cookies of this process, constant like [`process_hmac_secret`].
pub fn process_session_secret() -> String {
    static SECRET: OnceLock<String> = OnceLock::new();
    SECRET.get_or_init(random_secret).clone()
}

/// RSA key pair of this process: private then public key, both PKCS#1 PEM encoded in Base64.
///
/// The pair is generated at the first call, which can take a few seconds on a small computer.
/// It replaces a pair that was generated at build time: every copy of a released binary carried
/// the same private key, readable by anyone who downloaded it.
///
/// ### Panics
///
/// Panics when the system cannot generate a key. The server could not sign any token then.
pub fn process_rs256_key_pair() -> (String, String) {
    static PAIR: OnceLock<(String, String)> = OnceLock::new();
    PAIR.get_or_init(|| {
        let private = RsaPrivateKey::new(&mut rsa::rand_core::OsRng, RSA_BITS)
            .expect("an RSA key pair can be generated");
        let public = RsaPublicKey::from(&private);
        let private_pem = private
            .to_pkcs1_pem(LineEnding::LF)
            .expect("a generated RSA key can be encoded");
        let public_pem = public
            .to_pkcs1_pem(LineEnding::LF)
            .expect("a generated RSA key can be encoded");
        (
            STANDARD.encode(private_pem.as_bytes()),
            STANDARD.encode(public_pem.as_bytes()),
        )
    })
    .clone()
}

/// Tell whether a password is written in the public sources or documentation.
///
/// ### Example
///
/// ```
/// use rust_photoacoustic::config::secrets::is_published_password;
///
/// assert!(is_published_password("admin123"));
/// assert!(!is_published_password("correct horse battery staple"));
/// ```
pub fn is_published_password(password: &str) -> bool {
    PUBLISHED_PASSWORDS.contains(&password)
}

/// Tell whether a private key is long enough to resist, `true` when it cannot be read.
///
/// An unreadable key signs nothing: the server reports it elsewhere, replacing it here would hide
/// the mistake.
fn is_long_enough(private_key_base64: &str) -> bool {
    STANDARD
        .decode(private_key_base64)
        .ok()
        .and_then(|pem| String::from_utf8(pem).ok())
        .and_then(|pem| RsaPrivateKey::from_pkcs1_pem(&pem).ok())
        .is_none_or(|key| key.size() * 8 >= RSA_BITS)
}

/// Replace the published or breakable secrets of a configuration by random ones.
///
/// ### Parameters
///
/// * `config` - The section to protect, changed in place. The file is not modified: a warning
///   that disappears by itself would leave the user unaware of what happened.
///
/// ### Returns
///
/// One message for each problem found, without the value of the secret. The list is empty when
/// the configuration is sound.
///
/// ### Example
///
/// ```
/// use rust_photoacoustic::config::{secrets, VisualizationConfig};
///
/// let mut config = VisualizationConfig::default();
/// config.hmac_secret = "my-super-secret-jwt-key-for-photoacoustic-app".to_string();
/// assert_eq!(secrets::replace_published_secrets(&mut config).len(), 1);
/// assert!(secrets::replace_published_secrets(&mut config).is_empty());
/// ```
pub fn replace_published_secrets(config: &mut VisualizationConfig) -> Vec<String> {
    let example = example_secrets();
    let mut problems = Vec::new();

    // An empty secret is as well known as the example one: an HMAC accepts an empty key.
    if config.hmac_secret.is_empty()
        || config.hmac_secret == example.hmac_secret
        || DOCUMENTED_HMAC_SECRETS.contains(&config.hmac_secret.as_str())
    {
        config.hmac_secret = process_hmac_secret();
        problems.push(
            "visualization.hmac_secret is empty or public, a random one is used until the next \
             start. Create one with `openssl rand -base64 32`"
                .to_string(),
        );
    }

    if !example.session_secret.is_empty() && config.session_secret == example.session_secret {
        config.session_secret = process_session_secret();
        problems.push(
            "visualization.session_secret is public, a random one is used until the next start. \
             Create one with `openssl rand -base64 32`"
                .to_string(),
        );
    }

    let published_key = !example.rs256_private_key.is_empty()
        && config.rs256_private_key == example.rs256_private_key;
    if published_key || !is_long_enough(&config.rs256_private_key) {
        // Both halves change together: one half alone would make every token invalid.
        let (private, public) = process_rs256_key_pair();
        config.rs256_private_key = private;
        config.rs256_public_key = public;
        problems.push(format!(
            "visualization.rs256_private_key is public or shorter than {RSA_BITS} bits, a random \
             pair is used until the next start. Create one with the rs256keygen program"
        ));
    }

    // Only reported: a new certificate at each start would bring back the alert of the browser,
    // and teach the users to accept it without reading.
    if !example.key.is_empty() && config.key.as_deref() == Some(example.key.as_str()) {
        problems.push(
            "visualization.key is the public TLS key of the example: the connections can be read \
             or changed on the network. Install your own certificate"
                .to_string(),
        );
    }

    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Load the `visualization` section of the example as a user who copied it would.
    fn example_section() -> VisualizationConfig {
        let yaml: serde_yml::Value = serde_yml::from_str(EXAMPLE_CONFIG).unwrap();
        serde_yml::from_value(yaml.get("visualization").unwrap().clone()).unwrap()
    }

    /// Nothing of the example may sign a token or a cookie on a real server.
    #[test]
    fn the_secrets_of_the_example_are_all_replaced() {
        let example = example_section();
        let mut config = example.clone();
        assert_eq!(replace_published_secrets(&mut config).len(), 4);
        assert_ne!(config.hmac_secret, example.hmac_secret);
        assert_ne!(config.session_secret, example.session_secret);
        assert_ne!(config.rs256_private_key, example.rs256_private_key);
        assert_ne!(config.rs256_public_key, example.rs256_public_key);
    }

    /// The default values must be usable without any warning, otherwise it would be ignored.
    #[test]
    fn the_default_secrets_are_random_and_accepted() {
        let mut config = VisualizationConfig::default();
        assert!(replace_published_secrets(&mut config).is_empty());
        assert!(!DOCUMENTED_HMAC_SECRETS.contains(&config.hmac_secret.as_str()));
        assert_ne!(config.hmac_secret, config.session_secret);
        // A second reading of the same file must not look like a change.
        assert_eq!(
            config.hmac_secret,
            VisualizationConfig::default().hmac_secret
        );
    }

    /// The secrets chosen by the user are theirs: they must survive untouched.
    #[test]
    fn private_secrets_are_kept() {
        let mut config = VisualizationConfig {
            hmac_secret: "only-known-here".to_string(),
            session_secret: "only-known-here-too".to_string(),
            ..VisualizationConfig::default()
        };
        assert!(replace_published_secrets(&mut config).is_empty());
        assert_eq!(config.hmac_secret, "only-known-here");
        assert_eq!(config.session_secret, "only-known-here-too");
    }

    /// An empty HMAC key is a valid key for the library, hence an open door.
    #[test]
    fn an_empty_hmac_secret_is_replaced() {
        let mut config = VisualizationConfig {
            hmac_secret: String::new(),
            ..VisualizationConfig::default()
        };
        assert_eq!(replace_published_secrets(&mut config).len(), 1);
        assert!(!config.hmac_secret.is_empty());
    }

    /// A short modulus can be factored on an ordinary computer.
    #[test]
    fn a_short_rsa_key_is_replaced() {
        let short = RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 512).unwrap();
        let pem = short.to_pkcs1_pem(LineEnding::LF).unwrap();
        let mut config = VisualizationConfig {
            rs256_private_key: STANDARD.encode(pem.as_bytes()),
            ..VisualizationConfig::default()
        };
        assert_eq!(replace_published_secrets(&mut config).len(), 1);
        assert_eq!(config.rs256_private_key, process_rs256_key_pair().0);
        assert_eq!(config.rs256_public_key, process_rs256_key_pair().1);
    }
}

//! Reading, checking and writing of the configuration file.
//!
//! A wrong file must be refused at the start with an explanation, because the instrument may then
//! run for months without anybody looking at it. The file is checked in three steps: the JSON
//! schema, the conversion into the Rust structures, then the rules that a schema cannot express.
//!
//! Most of the invalid cases only check that a file is refused, and not why. A file with a second
//! mistake, not intended, would pass as well. To add a case, start from a valid file, change one
//! thing only, and compare the message of the error when it is written by this program, as test 7
//! does.
//!
//! The keys and secrets below are examples made for these tests. They protect nothing, and the
//! program replaces the published ones when it loads them.

use anyhow::Result;
use rust_photoacoustic::config::{
    AccessConfig, AcquisitionConfig, Config, GenerixConfig, ModbusConfig, PhotoacousticConfig,
    VisualizationConfig, USER_SESSION_SEPARATOR,
};
use std::fs;
use tempfile::tempdir;

/// Writes a configuration, reads it again, then overrides it as the command line does.
///
/// It protects three promises made to the user: a saved setting is found again after a restart, a
/// missing file is created with the default values, and an option of the command line wins over the
/// file.
#[test]
fn test_config_load_and_save() -> Result<()> {
    // A folder of its own: the tests run at the same time, and must not share a file nor leave one
    // behind.
    let temp_dir = tempdir()?;
    let config_path = temp_dir.path().join("config.yaml");

    // Create a custom config. The port, the address and the name differ from the default values:
    // with the same ones, a file that is not read at all would pass the test.
    let config = Config {
        visualization: VisualizationConfig {
            enabled: true,
            port: 8081,
            address: "192.168.1.1".to_string(),
            name: "TestServer".to_string(),
            cert: None,
            key: None,
            hmac_secret: "test-secret".to_string(),
            rs256_private_key: VisualizationConfig::default().rs256_private_key,
            rs256_public_key: VisualizationConfig::default().rs256_public_key,
            session_secret: "session-secret".to_string(),
            enable_compression: true,
            enable_local_visualization: false,
            output: vec![],
        },
        acquisition: AcquisitionConfig {
            enabled: false,
            interval_ms: 1000,
        },
        modbus: ModbusConfig {
            enabled: false,
            port: 502,
            address: "127.0.0.1".to_string(),
            write_enabled: false,
        },
        photoacoustic: PhotoacousticConfig::default(),
        access: AccessConfig::default(),
        generix: GenerixConfig::default(),
        panel: Default::default(),
        processing: rust_photoacoustic::config::ProcessingConfig::default(),
        thermal_regulation: rust_photoacoustic::config::ThermalRegulationConfig::default(),
    };

    // Save config to file, then read it back through the complete chain of checks: a file written
    // by the program must always be accepted by its own schema.
    config.save_to_file(&config_path)?;

    // Load config from file
    let loaded_config = Config::from_file(&config_path)?;

    // These three differ from the default values: they can only come from the file.
    assert_eq!(loaded_config.visualization.port, 8081);
    assert_eq!(loaded_config.visualization.address, "192.168.1.1");
    assert_eq!(loaded_config.visualization.name, "TestServer");

    // A first start has no file yet. The default one must be written, to give the user something to
    // edit, and must only listen on the local computer.
    let non_existent_path = temp_dir.path().join("non_existent.yaml");
    let default_config = Config::from_file(&non_existent_path)?;

    // Verify default config was created
    assert!(non_existent_path.exists());
    assert_eq!(default_config.visualization.port, 8080);
    assert_eq!(default_config.visualization.address, "127.0.0.1");

    // The options are given by position. In order: port, address, HMAC secret, daemon mode, input
    // device, input file, frequency, bandwidth, frame size, averages, then Modbus (enabled,
    // address, port) and access without a token from this computer. The function cannot refuse a
    // value: only the file goes through the schema.
    let mut config = Config::default();
    assert_eq!(config.visualization.port, 8080);
    assert_eq!(config.visualization.address, "127.0.0.1");
    // The source code is public: a constant default secret would let anybody sign an administrator
    // token.
    let random_secret = config.visualization.hmac_secret.clone();
    assert_ne!(
        random_secret, "my-super-secret-jwt-key-for-photoacoustic-app",
        "the default secret must not be the public one"
    );

    // Apply command-line arguments without HMAC secret. An absent option must leave the setting
    // alone, and above all not erase the secret.
    config.apply_args(
        Some(9000),
        Some("192.168.0.1".to_string()),
        None,
        true,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    );

    // Verify values were overridden, and that the secret is still the one of the first check: an
    // absent option must not replace it.
    assert_eq!(config.visualization.port, 9000);
    assert_eq!(config.visualization.address, "192.168.0.1");
    assert_eq!(config.visualization.hmac_secret, random_secret);

    // Apply command-line arguments with HMAC secret. The secret may also be given to the command,
    // to keep it out of the configuration file.
    //
    // The daemon mode, `true` in both calls, also enables the web server whatever the file says,
    // which is easy to overlook when a test fails.
    config.apply_args(
        Some(9000),
        Some("192.168.0.1".to_string()),
        Some("new-secret-key".to_string()),
        true,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    );

    // Verify HMAC secret was overridden
    assert_eq!(config.visualization.hmac_secret, "new-secret-key");

    Ok(())
}

/// Goes through valid and invalid files, each made to check a single point.
///
/// The accepted files matter as much as the refused ones: too strict a rule would stop, after an
/// update, an instrument whose configuration was right. They cover the ways of writing an address,
/// since the server must be able to listen on an IPv4 or an IPv6 network.
#[test]
fn test_yaml_validation() -> Result<()> {
    // A refused file makes the program write a sample beside it, for the user to start from. The
    // folder also collects these samples, one per invalid case.
    let temp_dir = tempdir()?;

    // Test 1: Valid YAML configuration with IPv4. It is the reference: the other files of this test
    // look like it, except for the point that they check.
    let valid_ipv4_path = temp_dir.path().join("valid_ipv4_config.yaml");
    let valid_ipv4_yaml = r#"
# Photoacoustic Flexible Gas Analyzer Configuration with IPv4
visualization:
  port: 8080
  address: "127.0.0.1"
  name: "TestServer"
  hmac_secret: my-super-secret-jwt-key-for-photoacoustic-app
  rs256_private_key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpNSUdyQWdFQUFpRUFyd0FZcXAvdGVvaUE4N2FWQStJTjQ1U1RvMTdMUVZPbGRUT3FJeHhQeElNQ0F3RUFBUUlnCldRVlpodUpYOGE4aXVkYzFNb1o1dldYcmxwdFlEUTQ3RXUwa2pNVVA2T0VDRVFEUjEyN0RsZWNKNU80V3B2VEcKdnQ1YkFoRUExWDZ4ZVVzUXpISkZTYlV4eXZEYStRSVJBS2Z1b05ZbHdTQko5Y0JySExseFJzRUNFUURCcTBOZApqNTMyaUxhWURablV5amNwQWhCSG9CU1JSTS9ESVA5dWE1MDhYMEtOCi0tLS0tRU5EIFJTQSBQUklWQVRFIEtFWS0tLS0tCg==
  rs256_public_key: LS0tLS1CRUdJTiBSU0EgUFVCTElDIEtFWS0tLS0tCk1DZ0NJUUN2QUJpcW4rMTZpSUR6dHBVRDRnM2psSk9qWHN0QlU2VjFNNm9qSEUvRWd3SURBUUFCCi0tLS0tRU5EIFJTQSBQVUJMSUMgS0VZLS0tLS0K
  enabled: true
  session_secret: /qCJ7RyQIugza05wgFNN6R+c2/afrKlG5jJfZ0oQPis=
"#;
    fs::write(&valid_ipv4_path, valid_ipv4_yaml)?;

    // The ordinary case. If it fails, the other results of this test mean nothing.
    let result = Config::from_file(&valid_ipv4_path);
    assert!(
        result.is_ok(),
        "Valid YAML with IPv4 should pass validation"
    );

    // Test 1b: Valid YAML configuration with standard IPv6. The prefix 2001:db8 is reserved for
    // examples: it can never be the address of a real computer.
    let valid_ipv6_path = temp_dir.path().join("valid_ipv6_config.yaml");
    let valid_ipv6_yaml = r#"
# Photoacoustic Flexible Gas Analyzer Configuration with IPv6
visualization:
  port: 8080
  address: "2001:db8::1"
  name: "TestServer"
  hmac_secret: my-super-secret-jwt-key-for-photoacoustic-app
  rs256_private_key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpNSUdyQWdFQUFpRUFyd0FZcXAvdGVvaUE4N2FWQStJTjQ1U1RvMTdMUVZPbGRUT3FJeHhQeElNQ0F3RUFBUUlnCldRVlpodUpYOGE4aXVkYzFNb1o1dldYcmxwdFlEUTQ3RXUwa2pNVVA2T0VDRVFEUjEyN0RsZWNKNU80V3B2VEcKdnQ1YkFoRUExWDZ4ZVVzUXpISkZTYlV4eXZEYStRSVJBS2Z1b05ZbHdTQko5Y0JySExseFJzRUNFUURCcTBOZApqNTMyaUxhWURablV5amNwQWhCSG9CU1JSTS9ESVA5dWE1MDhYMEtOCi0tLS0tRU5EIFJTQSBQUklWQVRFIEtFWS0tLS0tCg==
  rs256_public_key: LS0tLS1CRUdJTiBSU0EgUFVCTElDIEtFWS0tLS0tCk1DZ0NJUUN2QUJpcW4rMTZpSUR6dHBVRDRnM2psSk9qWHN0QlU2VjFNNm9qSEUvRWd3SURBUUFCCi0tLS0tRU5EIFJTQSBQVUJMSUMgS0VZLS0tLS0K
  enabled: true
  session_secret: /qCJ7RyQIugza05wgFNN6R+c2/afrKlG5jJfZ0oQPis=
"#;
    fs::write(&valid_ipv6_path, valid_ipv6_yaml)?;

    // Shortened form, "::" standing for a series of zeros.
    let result = Config::from_file(&valid_ipv6_path);
    assert!(
        result.is_ok(),
        "Valid YAML with standard IPv6 should pass validation"
    );

    // Test 1c: Valid YAML configuration with IPv6 localhost. The shortest address that still holds
    // a digit.
    let ipv6_localhost_path = temp_dir.path().join("ipv6_localhost_config.yaml");
    let ipv6_localhost_yaml = r#"
# Photoacoustic Flexible Gas Analyzer Configuration with IPv6 localhost
visualization:
  port: 8080
  address: "::1"
  name: "TestServer"
  hmac_secret: my-super-secret-jwt-key-for-photoacoustic-app
  rs256_private_key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpNSUdyQWdFQUFpRUFyd0FZcXAvdGVvaUE4N2FWQStJTjQ1U1RvMTdMUVZPbGRUT3FJeHhQeElNQ0F3RUFBUUlnCldRVlpodUpYOGE4aXVkYzFNb1o1dldYcmxwdFlEUTQ3RXUwa2pNVVA2T0VDRVFEUjEyN0RsZWNKNU80V3B2VEcKdnQ1YkFoRUExWDZ4ZVVzUXpISkZTYlV4eXZEYStRSVJBS2Z1b05ZbHdTQko5Y0JySExseFJzRUNFUURCcTBOZApqNTMyaUxhWURablV5amNwQWhCSG9CU1JSTS9ESVA5dWE1MDhYMEtOCi0tLS0tRU5EIFJTQSBQUklWQVRFIEtFWS0tLS0tCg==
  rs256_public_key: LS0tLS1CRUdJTiBSU0EgUFVCTElDIEtFWS0tLS0tCk1DZ0NJUUN2QUJpcW4rMTZpSUR6dHBVRDRnM2psSk9qWHN0QlU2VjFNNm9qSEUvRWd3SURBUUFCCi0tLS0tRU5EIFJTQSBQVUJMSUMgS0VZLS0tLS0K
  enabled: true
  session_secret: /qCJ7RyQIugza05wgFNN6R+c2/afrKlG5jJfZ0oQPis=
"#;
    fs::write(&ipv6_localhost_path, ipv6_localhost_yaml)?;

    // The local computer: the safest address, thus a frequent one.
    let result = Config::from_file(&ipv6_localhost_path);
    assert!(
        result.is_ok(),
        "Valid YAML with IPv6 localhost should pass validation"
    );

    // Test 1d: Valid YAML configuration with IPv6 any address. It holds no digit at all, and is
    // nevertheless valid: a check that looks for groups of digits would refuse it.
    let ipv6_any_path = temp_dir.path().join("ipv6_any_config.yaml");
    let ipv6_any_yaml = r#"
# Photoacoustic Flexible Gas Analyzer Configuration with IPv6 any address
visualization:
  port: 8080
  address: "::"
  name: "TestServer"
  hmac_secret: my-super-secret-jwt-key-for-photoacoustic-app
  rs256_private_key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpNSUdyQWdFQUFpRUFyd0FZcXAvdGVvaUE4N2FWQStJTjQ1U1RvMTdMUVZPbGRUT3FJeHhQeElNQ0F3RUFBUUlnCldRVlpodUpYOGE4aXVkYzFNb1o1dldYcmxwdFlEUTQ3RXUwa2pNVVA2T0VDRVFEUjEyN0RsZWNKNU80V3B2VEcKdnQ1YkFoRUExWDZ4ZVVzUXpISkZTYlV4eXZEYStRSVJBS2Z1b05ZbHdTQko5Y0JySExseFJzRUNFUURCcTBOZApqNTMyaUxhWURablV5amNwQWhCSG9CU1JSTS9ESVA5dWE1MDhYMEtOCi0tLS0tRU5EIFJTQSBQUklWQVRFIEtFWS0tLS0tCg==
  rs256_public_key: LS0tLS1CRUdJTiBSU0EgUFVCTElDIEtFWS0tLS0tCk1DZ0NJUUN2QUJpcW4rMTZpSUR6dHBVRDRnM2psSk9qWHN0QlU2VjFNNm9qSEUvRWd3SURBUUFCCi0tLS0tRU5EIFJTQSBQVUJMSUMgS0VZLS0tLS0K
  enabled: true
  session_secret: /qCJ7RyQIugza05wgFNN6R+c2/afrKlG5jJfZ0oQPis=
"#;
    fs::write(&ipv6_any_path, ipv6_any_yaml)?;

    // Every interface of the computer, needed to reach the instrument from the network.
    let result = Config::from_file(&ipv6_any_path);
    assert!(
        result.is_ok(),
        "Valid YAML with IPv6 any address should pass validation"
    );

    // Test 1e: Valid YAML configuration with full IPv6 address, without any of the shortcuts used
    // in the previous cases.
    let full_ipv6_path = temp_dir.path().join("full_ipv6_config.yaml");
    let full_ipv6_yaml = r#"
# Photoacoustic Flexible Gas Analyzer Configuration with full IPv6
visualization:
  port: 8080
  address: "2001:0db8:85a3:0000:0000:8a2e:0370:7334"
  name: "TestServer"
  hmac_secret: my-super-secret-jwt-key-for-photoacoustic-app
  rs256_private_key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpNSUdyQWdFQUFpRUFyd0FZcXAvdGVvaUE4N2FWQStJTjQ1U1RvMTdMUVZPbGRUT3FJeHhQeElNQ0F3RUFBUUlnCldRVlpodUpYOGE4aXVkYzFNb1o1dldYcmxwdFlEUTQ3RXUwa2pNVVA2T0VDRVFEUjEyN0RsZWNKNU80V3B2VEcKdnQ1YkFoRUExWDZ4ZVVzUXpISkZTYlV4eXZEYStRSVJBS2Z1b05ZbHdTQko5Y0JySExseFJzRUNFUURCcTBOZApqNTMyaUxhWURablV5amNwQWhCSG9CU1JSTS9ESVA5dWE1MDhYMEtOCi0tLS0tRU5EIFJTQSBQUklWQVRFIEtFWS0tLS0tCg==
  rs256_public_key: LS0tLS1CRUdJTiBSU0EgUFVCTElDIEtFWS0tLS0tCk1DZ0NJUUN2QUJpcW4rMTZpSUR6dHBVRDRnM2psSk9qWHN0QlU2VjFNNm9qSEUvRWd3SURBUUFCCi0tLS0tRU5EIFJTQSBQVUJMSUMgS0VZLS0tLS0K
  enabled: true
  session_secret: /qCJ7RyQIugza05wgFNN6R+c2/afrKlG5jJfZ0oQPis=
"#;
    fs::write(&full_ipv6_path, full_ipv6_yaml)?;

    // Full form, as given by some network tools.
    let result = Config::from_file(&full_ipv6_path);
    assert!(
        result.is_ok(),
        "Valid YAML with full IPv6 should pass validation"
    );

    // Test 1f: Invalid YAML configuration with bracketed IPv6 address for port bindings (draft
    // 2020-12)
    let bracketed_ipv6_path = temp_dir.path().join("bracketed_ipv6_config.yaml");
    let bracketed_ipv6_yaml = r#"
# Photoacoustic Flexible Gas Analyzer Configuration with bracketed IPv6
visualization:
  port: 8080
  address: "[::0]"
  name: "TestServer"
  hmac_secret: my-super-secret-jwt-key-for-photoacoustic-app
  rs256_private_key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpNSUdyQWdFQUFpRUFyd0FZcXAvdGVvaUE4N2FWQStJTjQ1U1RvMTdMUVZPbGRUT3FJeHhQeElNQ0F3RUFBUUlnCldRVlpodUpYOGE4aXVkYzFNb1o1dldYcmxwdFlEUTQ3RXUwa2pNVVA2T0VDRVFEUjEyN0RsZWNKNU80V3B2VEcKdnQ1YkFoRUExWDZ4ZVVzUXpISkZTYlV4eXZEYStRSVJBS2Z1b05ZbHdTQko5Y0JySExseFJzRUNFUURCcTBOZApqNTMyaUxhWURablV5amNwQWhCSG9CU1JSTS9ESVA5dWE1MDhYMEtOCi0tLS0tRU5EIFJTQSBQUklWQVRFIEtFWS0tLS0tCg==
  rs256_public_key: LS0tLS1CRUdJTiBSU0EgUFVCTElDIEtFWS0tLS0tCk1DZ0NJUUN2QUJpcW4rMTZpSUR6dHBVRDRnM2psSk9qWHN0QlU2VjFNNm9qSEUvRWd3SURBUUFCCi0tLS0tRU5EIFJTQSBQVUJMSUMgS0VZLS0tLS0K
  enabled: true
  session_secret: /qCJ7RyQIugza05wgFNN6R+c2/afrKlG5jJfZ0oQPis=
"#;
    fs::write(&bracketed_ipv6_path, bracketed_ipv6_yaml)?;

    // Must be refused: the brackets belong to the address of a web page, where they separate the
    // address from the port. Here the port has its own field, and the "ipv6" format of the schema
    // does not know the brackets.
    let result = Config::from_file(&bracketed_ipv6_path);
    assert!(
        result.is_err(),
        "Valid YAML with bracketed IPv6 should not pass validation"
    );

    // Test 2: Invalid YAML - missing required field. The instrument is recognized by its name when
    // a site has several of them.
    let missing_field_path = temp_dir.path().join("missing_field.yaml");
    let missing_field_yaml = r#"
# Missing required name field
visualization:
  port: 8080
  address: "127.0.0.1"
  hmac_secret: my-super-secret-jwt-key-for-photoacoustic-app
  rs256_private_key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpNSUdyQWdFQUFpRUFyd0FZcXAvdGVvaUE4N2FWQStJTjQ1U1RvMTdMUVZPbGRUT3FJeHhQeElNQ0F3RUFBUUlnCldRVlpodUpYOGE4aXVkYzFNb1o1dldYcmxwdFlEUTQ3RXUwa2pNVVA2T0VDRVFEUjEyN0RsZWNKNU80V3B2VEcKdnQ1YkFoRUExWDZ4ZVVzUXpISkZTYlV4eXZEYStRSVJBS2Z1b05ZbHdTQko5Y0JySExseFJzRUNFUURCcTBOZApqNTMyaUxhWURablV5amNwQWhCSG9CU1JSTS9ESVA5dWE1MDhYMEtOCi0tLS0tRU5EIFJTQSBQUklWQVRFIEtFWS0tLS0tCg==
  rs256_public_key: LS0tLS1CRUdJTiBSU0EgUFVCTElDIEtFWS0tLS0tCk1DZ0NJUUN2QUJpcW4rMTZpSUR6dHBVRDRnM2psSk9qWHN0QlU2VjFNNm9qSEUvRWd3SURBUUFCCi0tLS0tRU5EIFJTQSBQVUJMSUMgS0VZLS0tLS0K
  enabled: true
  session_secret: /qCJ7RyQIugza05wgFNN6R+c2/afrKlG5jJfZ0oQPis=
"#;
    fs::write(&missing_field_path, missing_field_yaml)?;

    // `name` has no default value in the schema: its absence is an error, not an empty name.
    let result = Config::from_file(&missing_field_path);
    assert!(
        result.is_err(),
        "YAML missing required field should fail validation"
    );

    // Test 3: Invalid YAML - incorrectly named field, as after a typing error.
    let wrong_field_path = temp_dir.path().join("wrong_field.yaml");
    let wrong_field_yaml = r#"
# Field "wrong_port" instead of "port"
visualization:
  wrong_port: 8080
  address: "127.0.0.1"
  name: "TestServer"
  hmac_secret: my-super-secret-jwt-key-for-photoacoustic-app
  rs256_private_key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpNSUdyQWdFQUFpRUFyd0FZcXAvdGVvaUE4N2FWQStJTjQ1U1RvMTdMUVZPbGRUT3FJeHhQeElNQ0F3RUFBUUlnCldRVlpodUpYOGE4aXVkYzFNb1o1dldYcmxwdFlEUTQ3RXUwa2pNVVA2T0VDRVFEUjEyN0RsZWNKNU80V3B2VEcKdnQ1YkFoRUExWDZ4ZVVzUXpISkZTYlV4eXZEYStRSVJBS2Z1b05ZbHdTQko5Y0JySExseFJzRUNFUURCcTBOZApqNTMyaUxhWURablV5amNwQWhCSG9CU1JSTS9ESVA5dWE1MDhYMEtOCi0tLS0tRU5EIFJTQSBQUklWQVRFIEtFWS0tLS0tCg==
  rs256_public_key: LS0tLS1CRUdJTiBSU0EgUFVCTElDIEtFWS0tLS0tCk1DZ0NJUUN2QUJpcW4rMTZpSUR6dHBVRDRnM2psSk9qWHN0QlU2VjFNNm9qSEUvRWd3SURBUUFCCi0tLS0tRU5EIFJTQSBQVUJMSUMgS0VZLS0tLS0K
  enabled: true
  session_secret: /qCJ7RyQIugza05wgFNN6R+c2/afrKlG5jJfZ0oQPis=
"#;
    fs::write(&wrong_field_path, wrong_field_yaml)?;

    // The schema accepts unknown fields. The file is refused because `port` is then missing, which
    // is how a misspelt required field is found. A misspelt optional field, on the other hand, is
    // ignored without any message.
    let result = Config::from_file(&wrong_field_path);
    assert!(
        result.is_err(),
        "YAML with incorrect field names should fail validation"
    );

    // Test 4: Invalid YAML - value outside allowed range. The value is a correct number, only its
    // size is wrong.
    let invalid_range_path = temp_dir.path().join("invalid_range.yaml");
    let invalid_range_yaml = r#"
# Port outside allowed range (1-65535)
visualization:
  port: 70000
  address: "127.0.0.1"
  name: "TestServer"
  hmac_secret: my-super-secret-jwt-key-for-photoacoustic-app
  rs256_private_key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpNSUdyQWdFQUFpRUFyd0FZcXAvdGVvaUE4N2FWQStJTjQ1U1RvMTdMUVZPbGRUT3FJeHhQeElNQ0F3RUFBUUlnCldRVlpodUpYOGE4aXVkYzFNb1o1dldYcmxwdFlEUTQ3RXUwa2pNVVA2T0VDRVFEUjEyN0RsZWNKNU80V3B2VEcKdnQ1YkFoRUExWDZ4ZVVzUXpISkZTYlV4eXZEYStRSVJBS2Z1b05ZbHdTQko5Y0JySExseFJzRUNFUURCcTBOZApqNTMyaUxhWURablV5amNwQWhCSG9CU1JSTS9ESVA5dWE1MDhYMEtOCi0tLS0tRU5EIFJTQSBQUklWQVRFIEtFWS0tLS0tCg==
  rs256_public_key: LS0tLS1CRUdJTiBSU0EgUFVCTElDIEtFWS0tLS0tCk1DZ0NJUUN2QUJpcW4rMTZpSUR6dHBVRDRnM2psSk9qWHN0QlU2VjFNNm9qSEUvRWd3SURBUUFCCi0tLS0tRU5EIFJTQSBQVUJMSUMgS0VZLS0tLS0K
  enabled: true
  session_secret: /qCJ7RyQIugza05wgFNN6R+c2/afrKlG5jJfZ0oQPis=
"#;
    fs::write(&invalid_range_path, invalid_range_yaml)?;

    // Such a number does not fit in the 16 bits of a port. The schema explains it better than the
    // conversion would. The highest port it accepts is 65534.
    let result = Config::from_file(&invalid_range_path);
    assert!(
        result.is_err(),
        "YAML with value outside allowed range should fail validation"
    );

    // Test 5: Invalid YAML - invalid address format. Without this check, the mistake would only
    // appear when the server tries to open its port.
    let invalid_address_path = temp_dir.path().join("invalid_address.yaml");
    let invalid_address_yaml = r#"
# Invalid IP address format
visualization:
  port: 8080
  address: "not-an-ip-address"
  name: "TestServer"
  hmac_secret: my-super-secret-jwt-key-for-photoacoustic-app
  rs256_private_key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpNSUdyQWdFQUFpRUFyd0FZcXAvdGVvaUE4N2FWQStJTjQ1U1RvMTdMUVZPbGRUT3FJeHhQeElNQ0F3RUFBUUlnCldRVlpodUpYOGE4aXVkYzFNb1o1dldYcmxwdFlEUTQ3RXUwa2pNVVA2T0VDRVFEUjEyN0RsZWNKNU80V3B2VEcKdnQ1YkFoRUExWDZ4ZVVzUXpISkZTYlV4eXZEYStRSVJBS2Z1b05ZbHdTQko5Y0JySExseFJzRUNFUURCcTBOZApqNTMyaUxhWURablV5amNwQWhCSG9CU1JSTS9ESVA5dWE1MDhYMEtOCi0tLS0tRU5EIFJTQSBQUklWQVRFIEtFWS0tLS0tCg==
  rs256_public_key: LS0tLS1CRUdJTiBSU0EgUFVCTElDIEtFWS0tLS0tCk1DZ0NJUUN2QUJpcW4rMTZpSUR6dHBVRDRnM2psSk9qWHN0QlU2VjFNNm9qSEUvRWd3SURBUUFCCi0tLS0tRU5EIFJTQSBQVUJMSUMgS0VZLS0tLS0K
  enabled: true
  session_secret: /qCJ7RyQIugza05wgFNN6R+c2/afrKlG5jJfZ0oQPis=
"#;
    fs::write(&invalid_address_path, invalid_address_yaml)?;

    // Must be refused, by the schema: the later check of the address only writes a message. A host
    // name is not accepted either, the server needs the address of an interface.
    let result = Config::from_file(&invalid_address_path);
    assert!(result.is_err(), "YAML with invalid address should not pass");

    // Test 6: Invalid YAML - malformed certificate. The "!" does not exist in base64. The key is
    // correct, so that only the certificate can be the cause of the refusal.
    let invalid_cert_path = temp_dir.path().join("invalid_cert.yaml");
    let invalid_cert_yaml = r#"
# Invalid base64 in certificate
visualization:
  port: 8080
  address: "127.0.0.1"
  name: "TestServer"
  cert: "this-is-not-valid-base64!"
  key: "SGVsbG8gV29ybGQ="
  hmac_secret: "test-secret"
  rs256_private_key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpNSUdyQWdFQUFpRUFyd0FZcXAvdGVvaUE4N2FWQStJTjQ1U1RvMTdMUVZPbGRUT3FJeHhQeElNQ0F3RUFBUUlnCldRVlpodUpYOGE4aXVkYzFNb1o1dldYcmxwdFlEUTQ3RXUwa2pNVVA2T0VDRVFEUjEyN0RsZWNKNU80V3B2VEcKdnQ1YkFoRUExWDZ4ZVVzUXpISkZTYlV4eXZEYStRSVJBS2Z1b05ZbHdTQko5Y0JySExseFJzRUNFUURCcTBOZApqNTMyaUxhWURablV5amNwQWhCSG9CU1JSTS9ESVA5dWE1MDhYMEtOCi0tLS0tRU5EIFJTQSBQUklWQVRFIEtFWS0tLS0tCg==
  rs256_public_key: LS0tLS1CRUdJTiBSU0EgUFVCTElDIEtFWS0tLS0tCk1DZ0NJUUN2QUJpcW4rMTZpSUR6dHBVRDRnM2psSk9qWHN0QlU2VjFNNm9qSEUvRWd3SURBUUFCCi0tLS0tRU5EIFJTQSBQVUJMSUMgS0VZLS0tLS0K
  enabled: true
  session_secret: /qCJ7RyQIugza05wgFNN6R+c2/afrKlG5jJfZ0oQPis=
"#;
    fs::write(&invalid_cert_path, invalid_cert_yaml)?;

    // The schema only asks for a text. The decoding is tried afterwards, so that the error is
    // reported at once, with the name of the faulty field.
    let result = Config::from_file(&invalid_cert_path);
    assert!(
        result.is_err(),
        "YAML with invalid base64 certificate should fail validation"
    );

    // Test 7: Invalid YAML - certificate without key. Starting without encryption instead would
    // expose the passwords, while the user believes them protected.
    let missing_key_path = temp_dir.path().join("missing_key.yaml");
    let missing_key_yaml = r#"
# Certificate provided without key
visualization:
  port: 8080
  address: "127.0.0.1"
  name: "TestServer"
  cert: "SGVsbG8gV29ybGQ="
  key: null
  hmac_secret: "test-secret"
  rs256_private_key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpNSUdyQWdFQUFpRUFyd0FZcXAvdGVvaUE4N2FWQStJTjQ1U1RvMTdMUVZPbGRUT3FJeHhQeElNQ0F3RUFBUUlnCldRVlpodUpYOGE4aXVkYzFNb1o1dldYcmxwdFlEUTQ3RXUwa2pNVVA2T0VDRVFEUjEyN0RsZWNKNU80V3B2VEcKdnQ1YkFoRUExWDZ4ZVVzUXpISkZTYlV4eXZEYStRSVJBS2Z1b05ZbHdTQko5Y0JySExseFJzRUNFUURCcTBOZApqNTMyaUxhWURablV5amNwQWhCSG9CU1JSTS9ESVA5dWE1MDhYMEtOCi0tLS0tRU5EIFJTQSBQUklWQVRFIEtFWS0tLS0tCg==
  rs256_public_key: LS0tLS1CRUdJTiBSU0EgUFVCTElDIEtFWS0tLS0tCk1DZ0NJUUN2QUJpcW4rMTZpSUR6dHBVRDRnM2psSk9qWHN0QlU2VjFNNm9qSEUvRWd3SURBUUFCCi0tLS0tRU5EIFJTQSBQVUJMSUMgS0VZLS0tLS0K
  enabled: true
  session_secret: /qCJ7RyQIugza05wgFNN6R+c2/afrKlG5jJfZ0oQPis=
"#;
    fs::write(&missing_key_path, missing_key_yaml)?;

    // The message is checked too: "certificate without key" can be corrected by the user, whereas a
    // failure of the TLS library cannot be understood. This message can be compared safely, because
    // it is written by this program and not by a library.
    let result = Config::from_file(&missing_key_path);
    assert!(
        result.is_err(),
        "YAML with certificate but no key should fail validation"
    );
    if let Err(e) = result {
        assert!(
            e.to_string()
                .contains("SSL certificate provided without a key"),
            "Expected error about missing key, got: {}",
            e
        );
    }

    // Test 8: Invalid IPv6 format. Test 5 uses a text that looks like nothing; this one looks like
    // a real address, and needs a real check of the format.
    let invalid_ipv6_path = temp_dir.path().join("invalid_ipv6.yaml");
    let invalid_ipv6_yaml = r#"
# Invalid IPv6 format (too many segments)
visualization:
  port: 8080
  address: "2001:0db8:85a3:0000:0000:8a2e:0370:7334:5678"
  name: "TestServer"
  hmac_secret: my-super-secret-jwt-key-for-photoacoustic-app
  rs256_private_key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpNSUdyQWdFQUFpRUFyd0FZcXAvdGVvaUE4N2FWQStJTjQ1U1RvMTdMUVZPbGRUT3FJeHhQeElNQ0F3RUFBUUlnCldRVlpodUpYOGE4aXVkYzFNb1o1dldYcmxwdFlEUTQ3RXUwa2pNVVA2T0VDRVFEUjEyN0RsZWNKNU80V3B2VEcKdnQ1YkFoRUExWDZ4ZVVzUXpISkZTYlV4eXZEYStRSVJBS2Z1b05ZbHdTQko5Y0JySExseFJzRUNFUURCcTBOZApqNTMyaUxhWURablV5amNwQWhCSG9CU1JSTS9ESVA5dWE1MDhYMEtOCi0tLS0tRU5EIFJTQSBQUklWQVRFIEtFWS0tLS0tCg==
  rs256_public_key: LS0tLS1CRUdJTiBSU0EgUFVCTElDIEtFWS0tLS0tCk1DZ0NJUUN2QUJpcW4rMTZpSUR6dHBVRDRnM2psSk9qWHN0QlU2VjFNNm9qSEUvRWd3SURBUUFCCi0tLS0tRU5EIFJTQSBQVUJMSUMgS0VZLS0tLS0K
  enabled: true
  session_secret: /qCJ7RyQIugza05wgFNN6R+c2/afrKlG5jJfZ0oQPis=
"#;
    fs::write(&invalid_ipv6_path, invalid_ipv6_yaml)?;

    // Nine groups instead of eight: having only valid digits and colons is not enough.
    let result = Config::from_file(&invalid_ipv6_path);
    assert!(
        result.is_err(),
        "YAML with invalid IPv6 format should fail validation"
    );

    Ok(())
}
/// A file whose permissions contain the separator of the user sessions must be refused.
///
/// This character is reserved to separate the fields of the session identifiers: inside a
/// permission it would be taken for the end of a field.
///
/// Limit of this test: it only checks that the file is refused. Here `access` is a list instead of
/// an object, and the schema only knows a fixed list of permissions. Both are refused before the
/// rule about the separator is reached.
#[test]
fn test_invalid_permission_separator() -> Result<()> {
    // Create a temporary directory
    let temp_dir = tempdir()?;
    let invalid_permission_path = temp_dir.path().join("invalid_permission.yaml");

    // Create a configuration with a user permission containing the USER_SESSION_SEPARATOR
    // character. The constant is inserted by `format!`, so the test follows it if the character
    // changes.
    //
    // The other permissions are correct ones, so that the separator is the only fault intended.
    let invalid_permission_yaml = format!(
        r#"
# Configuration with invalid permission containing the session separator character
visualization:
  port: 8080
  address: "127.0.0.1"
  name: "TestServer"
  hmac_secret: my-super-secret-jwt-key-for-photoacoustic-app
  rs256_private_key: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpNSUdyQWdFQUFpRUFyd0FZcXAvdGVvaUE4N2FWQStJTjQ1U1RvMTdMUVZPbGRUT3FJeHhQeElNQ0F3RUFBUUlnCldRVlpodUpYOGE4aXVkYzFNb1o1dldYcmxwdFlEUTQ3RXUwa2pNVVA2T0VDRVFEUjEyN0RsZWNKNU80V3B2VEcKdnQ1YkFoRUExWDZ4ZVVzUXpISkZTYlV4eXZEYStRSVJBS2Z1b05ZbHdTQko5Y0JySExseFJzRUNFUURCcTBOZApqNTMyaUxhWURablV5amNwQWhCSG9CU1JSTS9ESVA5dWE1MDhYMEtOCi0tLS0tRU5EIFJTQSBQUklWQVRFIEtFWS0tLS0tCg==
  rs256_public_key: LS0tLS1CRUdJTiBSU0EgUFVCTElDIEtFWS0tLS0tCk1DZ0NJUUN2QUJpcW4rMTZpSUR6dHBVRDRnM2psSk9qWHN0QlU2VjFNNm9qSEUvRWd3SURBUUFCCi0tLS0tRU5EIFJTQSBQVUJMSUMgS0VZLS0tLS0K
  enabled: true
  session_secret: /qCJ7RyQIugza05wgFNN6R+c2/afrKlG5jJfZ0oQPis=
access:
  - user: "admin"
    pass: "JDUkM2E2OUZwQW0xejZBbWV2QSRvMlhhN0lxcVdVU1VPTUh6UVJiM3JjRlRhZy9WYjdpSWJtZUJFaXA3Y1ZECg=="
    permissions: 
      - "read{}api"
      - "write{}api"
      - "admin{}api"
      - "openid"
      - "profile"
      - "email"
"#,
        USER_SESSION_SEPARATOR, USER_SESSION_SEPARATOR, USER_SESSION_SEPARATOR,
    );

    fs::write(&invalid_permission_path, invalid_permission_yaml)?;

    // The message is not compared: it comes from the schema here. To test the separator itself,
    // `access` must first be written in the format that the schema expects.
    let result = Config::from_file(&invalid_permission_path);

    // Verify that the validation failed with the expected error message
    assert!(
        result.is_err(),
        "Config with invalid permission separator should fail validation"
    );

    Ok(())
}

/// 96 kHz is within the schema, but did not fit in the 16 bits of the setting.
///
/// Frequencies above 65 535 Hz are needed to see a modulation above 32 kHz, since the sampling must
/// be at least twice as fast as the signal.
#[test]
fn a_high_sampling_rate_is_accepted() {
    // The example file is used, and only one line of it is changed: the test then follows the
    // format of the real files. It also checks the name `sampling_rate`, which the structure calls
    // `sample_rate`.
    let example = include_str!("../config.example.yaml");
    let line = example
        .lines()
        .find(|line| line.trim_start().starts_with("sampling_rate:"))
        .expect("the example sets the sampling rate");
    let indent = &line[..line.len() - line.trim_start().len()];
    let yaml = example.replacen(line, &format!("{indent}sampling_rate: 96000"), 1);
    let config: Config = serde_yml::from_str(&yaml).unwrap();
    assert_eq!(config.photoacoustic.sample_rate, 96_000);
}

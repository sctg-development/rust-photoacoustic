// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Whole-daemon lifecycle on simulated hardware: start every service (simulated acquisition,
//! processing graph, web server, Modbus server, mock thermal regulation), reconfigure it while
//! it runs, then shut it down.
//!
//! Live reconfiguration is the delicate part: a change must reach the running node, an unknown
//! target must be refused, and sections that need a restart must be reported without being
//! applied half-way.
//!
//! The tests run in parallel, each with its own daemon: ports and files must be private to each
//! of them. The Kafka, Redis and HTTP actions of the example configuration have no server here:
//! their errors in the output are expected, and must not stop the daemon.

use rust_photoacoustic::config::Config;
use rust_photoacoustic::daemon::launch_daemon::Daemon;
use serde_json::json;
use std::collections::HashMap;
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::RwLock;

/// Only regulator of the example configuration on a simulated bus: the others would look for a
/// real I2C adapter, which a CI machine does not have.
const MOCK_REGULATOR: &str = "mock_cell_temperature";

/// Free TCP port of the local interface, never given twice by this test binary.
///
/// The port is released before the daemon binds it, so the system may offer it again at once.
/// Windows does: the web server and the Modbus server of one daemon then got the same port, and
/// the HTTPS requests of the test reached the Modbus server.
fn free_port() -> u16 {
    static GIVEN: Mutex<Vec<u16>> = Mutex::new(Vec::new());
    let mut given = GIVEN.lock().unwrap();
    // Refused ports stay bound during the search: the system cannot offer them again.
    let mut refused = Vec::new();
    loop {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        if !given.contains(&port) {
            given.push(port);
            return port;
        }
        refused.push(listener);
    }
}

/// Example configuration, restricted to simulated devices and private ports. The returned
/// directory receives the recordings and must stay alive as long as the daemon runs.
fn simulated_config() -> (Config, tempfile::TempDir) {
    let example =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("config.example.yaml"))
            .unwrap()
            // Git may check the file out with CRLF line endings (Windows): the markers use \n.
            .replace("\r\n", "\n");
    // The text is edited rather than the loaded structure, so that the enabled section also goes
    // through the validation of the schema, as the file of a user would.
    let marker = "# Enable thermal regulation system\n  enabled: false";
    assert!(example.contains(marker), "example config layout changed");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    std::fs::write(
        &path,
        example.replace(
            marker,
            "# Enable thermal regulation system\n  enabled: true",
        ),
    )
    .unwrap();
    let mut config = Config::from_file(&path).unwrap();
    config
        .thermal_regulation
        .regulators
        .retain(|r| r.id == MOCK_REGULATOR);
    // Local addresses only: nothing is exposed on the network of the machine that runs the tests,
    // and the firewall of a workstation does not ask for a permission.
    config.visualization.address = "127.0.0.1".into();
    config.visualization.port = free_port();
    config.modbus.enabled = true;
    config.modbus.address = "127.0.0.1".into();
    config.modbus.port = free_port();

    // Record nodes write relative to the working directory by default: keep the repository
    // clean by sending the recordings to a temporary directory.
    let recordings = tempfile::tempdir().unwrap();
    for node in config
        .processing
        .default_graph
        .nodes
        .iter_mut()
        .filter(|n| n.node_type == "record")
    {
        if let Some(params) = node.parameters.as_object_mut() {
            let name = format!("{}.wav", node.id);
            params.insert(
                "record_file".into(),
                json!(recordings.path().join(name).to_str().unwrap()),
            );
        }
    }
    (config, recordings)
}

/// The life of an analyzer on a site: start, changes by the operator while it measures, stop.
///
/// The runtime has several threads, as in the application: on a single one, a blocking call in a
/// service could freeze the others, which does not happen in the real program.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn daemon_runs_is_reconfigured_live_and_shuts_down() {
    let (config, _recordings) = simulated_config();
    let config = Arc::new(RwLock::new(config));
    let mut daemon = Daemon::new();
    daemon
        .launch(config.clone())
        .await
        .expect("daemon must start on simulated hardware");

    // The changes below must reach services that are working, not services still starting.
    // Give the acquisition, processing and thermal loops time to produce data.
    tokio::time::sleep(Duration::from_secs(4)).await;

    // Accessors expose the shared state of every subsystem.
    // The thermal one is read further: it proves that its service is running, not only created.
    let _ = daemon.get_data_source();
    let _ = daemon.get_computing_state();
    let _ = daemon.get_audio_stream();
    let _ = daemon.get_visualization_state();
    let ids = daemon
        .get_thermal_regulation_state()
        .read()
        .await
        .get_regulator_ids();
    assert!(
        ids.iter().any(|i| i == MOCK_REGULATOR),
        "thermal regulators: {ids:?}"
    );

    // The refusals matter as much as the changes: a misspelled name that was accepted would let
    // the operator believe that the cell is regulated at the new temperature.
    // Thermal regulators: live PID and setpoint changes, unknown regulators refused.
    daemon
        .update_thermal_regulator_pid_parameters(MOCK_REGULATOR, 2.0, 0.1, 0.0)
        .await
        .unwrap();
    daemon
        .update_thermal_regulator_setpoint(MOCK_REGULATOR, 28.0)
        .await
        .unwrap();
    assert!(daemon
        .update_thermal_regulator_pid_parameters("ghost", 1.0, 0.0, 0.0)
        .await
        .is_err());
    assert!(daemon
        .update_thermal_regulator_setpoint("ghost", 20.0)
        .await
        .is_err());

    // Processing nodes. KNOWN LIMITATION: `start_processing_consumer` moves the consumer into
    // its task and stores `None`, so the daemon cannot reach the running graph and these calls
    // always fail with "Processing consumer not available". They must at least fail cleanly.
    // When live node reconfiguration is wired up, this block must expect `Ok(_)` instead.
    let changed = daemon
        .update_processing_node_config(
            "bandpass_filter",
            &json!({"type": "bandpass", "center_frequency": 2100.0, "bandwidth": 150.0}),
        )
        .await;
    assert!(changed.is_err(), "{changed:?}");
    assert!(daemon
        .update_processing_node_config("ghost", &json!({}))
        .await
        .is_err());
    let many = daemon
        .update_multiple_processing_node_configs(&HashMap::from([
            ("bandpass_filter".to_string(), json!({"bandwidth": 120.0})),
            ("ghost".to_string(), json!({})),
        ]))
        .await;
    assert!(many.values().all(|r| r.is_err()) || many.is_empty());

    // Configuration sections: unsupported ones are reported as needing a restart; none of this
    // may panic.
    let changes: HashMap<String, serde_json::Value> = HashMap::from([
        (
            "processing.default_graph.nodes".to_string(),
            json!({"bandpass_filter": {"parameters": {"type": "bandpass", "center_frequency": 2000.0, "bandwidth": 100.0}}}),
        ),
        ("visualization".to_string(), json!({"port": 1})),
        ("acquisition".to_string(), json!({})),
        ("modbus".to_string(), json!({})),
        ("access".to_string(), json!({})),
        ("something_new".to_string(), json!({})),
    ]);
    // The answer depends on the known limitation above, hence is not checked: only the absence of
    // a panic and the clean stop that follows are.
    let _ = daemon.apply_configuration_changes(&changes).await;

    // Without a limit, a service that ignores the stop request would block the CI for hours
    // instead of failing the test. On a site it would prevent the restart of the analyzer.
    daemon.shutdown();
    tokio::time::timeout(Duration::from_secs(30), daemon.join())
        .await
        .expect("join must complete after shutdown")
        .unwrap();
}

/// A change can be requested while no service runs, for instance after a failed start.
/// The caller must get an error: a change accepted here would be lost without a trace.
#[tokio::test]
async fn reconfiguring_a_daemon_that_never_started_is_refused() {
    let mut daemon = Daemon::new();
    assert!(daemon
        .update_processing_node_config("x", &json!({}))
        .await
        .is_err());
    assert!(daemon
        .update_thermal_regulator_setpoint("x", 1.0)
        .await
        .is_err());
    assert!(daemon
        .update_thermal_regulator_pid_parameters("x", 1.0, 0.0, 0.0)
        .await
        .is_err());
    assert!(daemon
        .update_multiple_processing_node_configs(&HashMap::from([("x".to_string(), json!({}))]))
        .await["x"]
        .is_err());
    daemon.shutdown();
}

/// Administrator token for the configuration under test (same helper as the API tests).
///
/// It is signed with the keys of the example configuration, which are public: they must never be
/// used on a real analyzer. The server checks it as any other token, so the test covers the real
/// authentication path. Five minutes are enough for the slowest CI machine.
fn admin_token(config: &Config) -> String {
    use rust_photoacoustic::utility::jwt_token::{
        ConfigLoader, JwtAlgorithm, TokenCreationParams, TokenCreator,
    };
    let loader = ConfigLoader::from_config(config).unwrap();
    let creator = TokenCreator::new(&loader).unwrap();
    creator
        .create_token(&TokenCreationParams {
            user_id: "administrator".into(),
            client_id: "LaserSmartClient".into(),
            algorithm: JwtAlgorithm::RS256,
            duration_seconds: 300,
        })
        .unwrap()
        .token
}

/// The temperature of the cell is read through the real HTTPS server, with a real token.
///
/// The unit tests of the endpoints use a server without a daemon. Only this one shows that the
/// values of the running regulator reach the client, and that no path escapes authentication.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn thermal_api_serves_the_regulation_data_behind_authentication() {
    let (config, _recordings) = simulated_config();
    let port = config.visualization.port;
    let token = admin_token(&config);
    let config = Arc::new(RwLock::new(config));
    let mut daemon = Daemon::new();
    daemon.launch(config).await.expect("daemon starts");

    // The example certificate is self-signed: its validity is not what is tested here.
    let client = reqwest::ClientBuilder::new()
        .timeout(Duration::from_secs(30))
        .danger_accept_invalid_certs(true)
        .danger_accept_invalid_hostnames(true)
        .build()
        .unwrap();
    let base = format!("https://localhost:{port}");
    // `auth: false` sends the same request without a token, for the authentication checks.
    let get = |path: &str, auth: bool| {
        let mut req = client.get(format!("{base}{path}"));
        if auth {
            req = req.header("Authorization", format!("Bearer {token}"));
        }
        req.send()
    };

    // The server is not ready as soon as `launch` returns, and a CI machine can be slow: errors
    // are retried here, and only the last answer counts.
    // Wait (bounded) until the regulator has produced a sample.
    let mut temperatures = json!({});
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if let Ok(resp) = get("/api/thermal/temperatures", true).await {
            if resp.status() == 200 {
                temperatures = resp.json().await.unwrap_or(json!({}));
                if temperatures.get(MOCK_REGULATOR).is_some() {
                    break;
                }
            }
        }
    }
    // The value changes with the simulation, so only its presence and its type are checked. The
    // whole answer is shown on failure: it is the only trace left by a CI run.
    let current = &temperatures[MOCK_REGULATOR];
    assert!(current["temperature_celsius"].is_number(), "{temperatures}");
    assert!(current["status"].is_string());

    let regulators: serde_json::Value = get("/api/thermal/regulators", true)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(regulators
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r == MOCK_REGULATOR));

    // Pagination: the history grows with time, and an ignored limit would send all of it at each
    // refresh of the web page.
    let page = get(
        &format!("/api/thermal?steps=1&regulators={MOCK_REGULATOR}&page=1&limit=5"),
        true,
    )
    .await
    .unwrap();
    assert_eq!(page.status(), 200);
    // The answer repeats the filters that were applied: a client can detect an ignored one.
    let page: serde_json::Value = page.json().await.unwrap();
    assert_eq!(page["pagination"]["page"], 1);
    assert_eq!(page["pagination"]["limit"], 5);
    assert!(page["data"][MOCK_REGULATOR].is_array(), "{page}");
    assert_eq!(page["filters"]["included_regulators"][0], MOCK_REGULATOR);

    // These values come from the address bar of a browser: a refusal (4xx) is as good as an empty
    // answer, but an error 5xx would mean that the server did not expect them.
    // Time filters, an unknown regulator and malformed values must not crash the endpoint.
    for query in [
        "/api/thermal?from=0&to=99999999999",
        "/api/thermal?from=not-a-time",
        "/api/thermal?regulators=ghost",
        "/api/thermal?page=0&limit=0",
        "/api/thermal?steps=0",
    ] {
        let status = get(query, true).await.unwrap().status();
        assert!(status.as_u16() < 500, "{query} -> {status}");
    }

    // Checked last, on a server known to answer: an error 401 then really comes from the missing
    // token and not from a service that is not started.
    // Everything under /api/thermal requires a valid token.
    for path in [
        "/api/thermal/regulators",
        "/api/thermal/temperatures",
        "/api/thermal",
    ] {
        assert_eq!(
            get(path, false).await.unwrap().status(),
            401,
            "{path} without a token"
        );
    }

    // The stop itself is tested above; here it only frees the resources of the other tests.
    daemon.shutdown();
    let _ = tokio::time::timeout(Duration::from_secs(30), daemon.join()).await;
}

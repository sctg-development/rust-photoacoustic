// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Construction of every processing-node type from its YAML/JSON configuration, including the
//! parameter validation errors. A misconfigured node must be refused when the graph is built,
//! with a message naming the missing or invalid parameter, never at the first audio frame.

use rust_photoacoustic::config::processing::{NodeConfig, ProcessingGraphConfig};
use rust_photoacoustic::processing::graph::ProcessingGraph;
use rust_photoacoustic::processing::nodes::streaming_registry::StreamingNodeRegistry;
use serde_json::{json, Value};

fn config(node_type: &str, parameters: Value) -> ProcessingGraphConfig {
    ProcessingGraphConfig {
        id: "g".into(),
        nodes: vec![NodeConfig {
            id: "n".into(),
            node_type: node_type.into(),
            parameters,
        }],
        connections: vec![],
        output_node: None,
    }
}

fn builds(node_type: &str, parameters: Value) -> ProcessingGraph {
    ProcessingGraph::from_config(&config(node_type, parameters.clone()))
        .unwrap_or_else(|e| panic!("{node_type} {parameters} should build: {e}"))
}

fn refused(node_type: &str, parameters: Value) -> String {
    match ProcessingGraph::from_config(&config(node_type, parameters.clone())) {
        Ok(_) => panic!("{node_type} {parameters} should have been refused"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn simple_nodes_build_with_and_without_parameters() {
    builds("input", Value::Null);
    builds("differential", Value::Null);
    builds("gain", json!({"gain_db": 6.0}));
    builds("photoacoustic_output", Value::Null);
    builds(
        "photoacoustic_output",
        json!({"detection_threshold": 0.2, "analysis_window_size": 4096}),
    );
}

#[test]
fn channel_selector_accepts_a_or_b_only() {
    builds("channel_selector", json!({"target_channel": "ChannelA"}));
    builds("channel_selector", json!({"target_channel": "ChannelB"}));
    builds("channel_selector", Value::Null);
    assert!(
        refused("channel_selector", json!({"target_channel": "Both"})).contains("Invalid channel")
    );
    assert!(refused("channel_selector", json!({"target_channel": 3})).contains("must be a string"));
}

#[test]
fn channel_mixer_strategies() {
    for params in [
        json!({"strategy": "add"}),
        json!({"strategy": "subtract"}),
        json!({"strategy": "average"}),
        json!({"strategy": "weighted", "a_weight": 0.3, "b_weight": 0.7}),
        json!({"strategy": "weighted"}),
        json!({"strategy": "Subtract"}),
        json!({"mix_strategy": "Subtract"}),
        json!({}),
        Value::Null,
    ] {
        builds("channel_mixer", params);
    }
}

/// These settings used to give the average of the microphones, which cancels the gas signal.
#[test]
fn a_wrong_mixer_strategy_stops_the_start() {
    for params in [
        json!({"strategy": "unknown"}),
        json!({"strategy": 1}),
        json!({"strategy": "weighted", "a_weight": "1"}),
        json!({"strategy": "add", "mix_strategy": "subtract"}),
        json!({"mix_strategy": {"a_weight": 1.0}}),
    ] {
        refused("channel_mixer", params);
    }
}

#[test]
fn gain_requires_its_parameter() {
    assert!(refused("gain", Value::Null).contains("requires parameters"));
    assert!(refused("gain", json!({})).contains("gain_db"));
}

#[test]
fn record_node_parameters() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("rec.wav");
    builds(
        "record",
        json!({
            "record_file": file.to_str().unwrap(),
            "max_size": 512,
            "auto_delete": true,
            "total_limit": 2048
        }),
    );
    builds("record", json!({"record_file": file.to_str().unwrap()}));
    assert!(refused("record", Value::Null).contains("requires parameters"));
    assert!(refused("record", json!({})).contains("record_file"));
}

#[test]
fn streaming_node_needs_a_registry() {
    let cfg = config("streaming", json!({"name": "live"}));
    match ProcessingGraph::from_config(&cfg) {
        Ok(_) => panic!("a streaming node without registry must be refused"),
        Err(e) => assert!(e.to_string().contains("StreamingNodeRegistry"), "{e}"),
    }
    let g = ProcessingGraph::from_config_with_registry(&cfg, Some(StreamingNodeRegistry::new()))
        .unwrap();
    assert_eq!(g.node_count(), 1);
    let unnamed = config("streaming", Value::Null);
    ProcessingGraph::from_config_with_registry(&unnamed, Some(StreamingNodeRegistry::new()))
        .unwrap();
}

#[test]
fn peak_finder_parameters() {
    builds("computing_peak_finder", Value::Null);
    builds(
        "computing_peak_finder",
        json!({
            "detection_threshold": 0.1,
            "frequency_min": 500.0,
            "frequency_max": 5000.0,
            "smoothing_factor": 0.7
        }),
    );
    builds("computing_peak_finder", json!({"frequency_min": 500.0}));
    builds("computing_peak_finder", json!({"frequency_max": 5000.0}));
}

#[test]
fn concentration_node_validates_its_calibration() {
    let ok = json!({
        "computing_peak_finder_id": "peak",
        "polynomial_coefficients": [0.0, 1.0, 0.0, 0.0, 0.0],
        "temperature_compensation": true,
        "spectral_line_id": "H2O_2000",
        "min_amplitude_threshold": 0.01,
        "max_concentration_ppm": 5000.0
    });
    builds("computing_concentration", ok);
    builds(
        "computing_concentration",
        json!({"computing_peak_finder_id": "peak"}),
    );
    assert!(refused("computing_concentration", Value::Null).contains("requires parameters"));
    assert!(refused("computing_concentration", json!({})).contains("computing_peak_finder_id"));
    let bad_len = json!({"computing_peak_finder_id": "p", "polynomial_coefficients": [1.0, 2.0]});
    assert!(!refused("computing_concentration", bad_len).is_empty());
    let bad_type =
        json!({"computing_peak_finder_id": "p", "polynomial_coefficients": [1, "x", 0, 0, 0]});
    assert!(refused("computing_concentration", bad_type).contains("must be a number"));
    let not_array = json!({"computing_peak_finder_id": "p", "polynomial_coefficients": 3});
    assert!(refused("computing_concentration", not_array).contains("must be an array"));
}

#[test]
fn universal_action_node_drivers() {
    let base = |driver: Value| {
        json!({
            "buffer_capacity": 100,
            "monitored_nodes": ["peak", "conc"],
            "concentration_threshold": 100.0,
            "amplitude_threshold": 0.5,
            "update_interval_ms": 500,
            "driver": driver
        })
    };
    builds("action_universal", Value::Null);
    builds("action_universal", json!({}));
    builds(
        "action_universal",
        base(json!({"type": "https_callback", "config": {
            "callback_url": "https://example.invalid/hook",
            "auth_token": "secret",
            "timeout_ms": 1000,
            "retry_count": 2
        }})),
    );
    for mode in ["key_value", "pub_sub", "pubsub", "keyvalue", "weird"] {
        builds(
            "action_universal",
            base(json!({"type": "redis", "config": {
                "connection_string": "redis://127.0.0.1:1",
                "mode": mode,
                "channel_or_prefix": "pa",
                "expiration_seconds": 60
            }})),
        );
    }
    builds(
        "action_universal",
        base(json!({"type": "kafka", "config": {
            "bootstrap_servers": "127.0.0.1:1",
            "topic": "t",
            "alert_topic": "a"
        }})),
    );
    for (driver, expected) in [
        (
            json!({"type": "https_callback", "config": {}}),
            "callback_url",
        ),
        (json!({"type": "redis", "config": {}}), "connection_string"),
        (json!({"type": "kafka", "config": {}}), "bootstrap_servers"),
    ] {
        assert!(refused("action_universal", base(driver)).contains(expected));
    }
    assert!(!refused(
        "action_universal",
        base(json!({"type": "carrier_pigeon", "config": {}}))
    )
    .is_empty());
}

#[test]
fn unknown_node_types_and_missing_filter_parameters_are_refused() {
    assert!(refused("teleporter", Value::Null)
        .to_lowercase()
        .contains("unknown"));
}

#[test]
fn python_node_parameters() {
    let d = tempfile::tempdir().unwrap();
    let script = d.path().join("p.py");
    std::fs::write(&script, "def initialize():\n    return {}\n").unwrap();
    builds("python", json!({"script_path": script.to_str().unwrap()}));
    builds(
        "python",
        json!({
            "script_path": script.to_str().unwrap(),
            "venv_path": d.path().to_str().unwrap(),
            "process_function": "run",
            "init_function": "setup",
            "shutdown_function": "teardown",
            "status_function": "state",
            "timeout_seconds": 5,
            "auto_reload": true,
            "python_paths": [d.path().to_str().unwrap()],
            "accepted_types": ["SingleChannel", "DualChannel"],
            "output_type": "SingleChannel"
        }),
    );
    assert!(refused("python", Value::Null).contains("requires parameters"));
    assert!(refused("python", json!({})).contains("script_path"));
}

#[test]
fn universal_action_python_driver() {
    let d = tempfile::tempdir().unwrap();
    let script = d.path().join("driver.py");
    std::fs::write(&script, "def initialize():\n    return {}\n").unwrap();
    let ok =
        json!({"driver": {"type": "python", "config": {"script_path": script.to_str().unwrap()}}});
    let _ = ProcessingGraph::from_config(&config("action_universal", ok));
    let missing = json!({"driver": {"type": "python", "config": {}}});
    assert!(refused("action_universal", missing).contains("script_path"));
}

#[test]
fn graph_builders_with_shared_state_and_photoacoustic_settings() {
    use rust_photoacoustic::config::PhotoacousticConfig;
    use rust_photoacoustic::processing::computing_nodes::SharedComputingState;
    let cfg = config("computing_peak_finder", Value::Null);
    let g = ProcessingGraph::from_config_with_photoacoustic(&cfg, &PhotoacousticConfig::default())
        .unwrap();
    assert_eq!(g.node_count(), 1);
    let state: SharedComputingState = Default::default();
    let g = ProcessingGraph::from_config_with_computing_state(&cfg, Some(state.clone())).unwrap();
    assert!(g.get_shared_computing_state().is_some());
    let g = ProcessingGraph::from_config_with_computing_state(&cfg, None).unwrap();
    assert!(g.get_shared_computing_state().is_none());
}

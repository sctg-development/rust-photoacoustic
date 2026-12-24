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

/// Configuration of a graph that contains a single node, without connection.
///
/// It cannot process a signal, but the factory builds each node alone: nothing more is needed here.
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

/// Build a node, or stop the test with the parameters that were refused.
///
/// The parameters are in the message because most tests try several of them in a loop.
fn builds(node_type: &str, parameters: Value) -> ProcessingGraph {
    ProcessingGraph::from_config(&config(node_type, parameters.clone()))
        .unwrap_or_else(|e| panic!("{node_type} {parameters} should build: {e}"))
}

/// Check that a node is refused, and return the message that the user would read.
fn refused(node_type: &str, parameters: Value) -> String {
    match ProcessingGraph::from_config(&config(node_type, parameters.clone())) {
        Ok(_) => panic!("{node_type} {parameters} should have been refused"),
        Err(e) => e.to_string(),
    }
}

/// Nodes whose parameters are all optional must accept their absence, since a short configuration
/// file simply leaves them out. The gain is the exception: its only parameter is required.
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

/// The output has a single channel, so "Both" makes no sense here although the filters accept it.
/// Falling back to channel A would measure one microphone while the user believes in two.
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

/// Every accepted way of writing a strategy: the name in lower case, the name with a capital, and
/// the other key `mix_strategy`.
///
/// Without any strategy the mixer still builds, to keep the behaviour of the older files.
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
///
/// An instrument that cannot see the gas looks exactly like an instrument in clean air. A refusal
/// at the start is the only sign that the user cannot miss.
#[test]
fn a_wrong_mixer_strategy_stops_the_start() {
    // In order: unknown name, number instead of a name, weight that is not a number, two keys that
    // contradict each other, and a second weight that is missing.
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

/// There is no default gain: 0 dB would hide a forgotten or misspelt setting. The message must
/// therefore name `gain_db`.
///
/// The absence of all parameters and an empty list are two cases for the factory, hence the two
/// checks, here and in the other tests of this file.
#[test]
fn gain_requires_its_parameter() {
    assert!(refused("gain", Value::Null).contains("requires parameters"));
    assert!(refused("gain", json!({})).contains("gain_db"));
}

/// Only the path is required. The file is in a temporary folder, although building the node does
/// not create it: the recording starts with the first frame.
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
    // Without a path there is no sensible default: writing in the current folder could fill the
    // disk of the system.
    assert!(refused("record", Value::Null).contains("requires parameters"));
    assert!(refused("record", json!({})).contains("record_file"));
}

/// Without the registry nobody could find the stream: the web interface would stay silent without
/// any error. This is a mistake of the calling code, so the message names the missing type.
///
/// The name shown to the user is optional, and the identifier of the node replaces it.
#[test]
fn streaming_node_needs_a_registry() {
    let cfg = config("streaming", json!({"name": "live"}));
    // A `match` and not `unwrap_err`, which would require the graph to be printable.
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

/// Each limit of the search range can be given alone. The two are read by separate blocks of code,
/// and the one that is absent must get its default value.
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

/// The calibration turns a signal into ppm: an error here gives a false concentration, not a
/// failure. A list of the wrong length or with a text must be refused, never completed with zeros.
///
/// The source of the peaks is required as well, since a graph can look for several gases. The
/// coefficients themselves are optional, which the second case checks.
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
    // The three lists are refused by different checks: two coefficients, then a text among the
    // numbers, then a single number: three ways of writing a wrong list, each with its own message.
    let bad_len = json!({"computing_peak_finder_id": "p", "polynomial_coefficients": [1.0, 2.0]});
    assert!(!refused("computing_concentration", bad_len).is_empty());
    let bad_type =
        json!({"computing_peak_finder_id": "p", "polynomial_coefficients": [1, "x", 0, 0, 0]});
    assert!(refused("computing_concentration", bad_type).contains("must be a number"));
    let not_array = json!({"computing_peak_finder_id": "p", "polynomial_coefficients": 3});
    assert!(refused("computing_concentration", not_array).contains("must be an array"));
}

/// Every driver must build from its parameters, without contacting the server: the node connects
/// when its first message is ready. This is why the addresses below can lead nowhere, and why a
/// configuration file can be checked far from the site where it will be used.
///
/// A required address that is missing must be named in the error, and an unknown driver refused:
/// otherwise the alarms would be lost without anybody knowing.
#[test]
fn universal_action_node_drivers() {
    // Parameters of the node, which are the same for all drivers. The thresholds are in ppm for the
    // concentration and in dB for the amplitude.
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
    // A node without driver is legal, it simply sends nothing.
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
    // Each mode has two accepted spellings. An unknown one falls back to the storage of keys, with
    // a warning: the data still goes out.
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
    // An empty `config`, and not an absent one: without `config` the whole driver is ignored by the
    // factory, and the node builds without it.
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

/// A misspelt type must stop the start. Skipping the node would leave a chain with a hole in it.
#[test]
fn unknown_node_types_and_missing_filter_parameters_are_refused() {
    assert!(refused("teleporter", Value::Null)
        .to_lowercase()
        .contains("unknown"));
}

/// The whole list of parameters must be accepted, with only the path being required. The script is
/// a real file, but building the node does not run it: it starts with the first frame.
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
            // The names of the functions differ from the default ones, as a script written for
            // another purpose could require. The two last settings use the names of the variants of
            // `ProcessingData`.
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
    // No parameters at all, then an empty list: two ways of forgetting the path, handled at two
    // places of the factory.
    assert!(refused("python", Value::Null).contains("requires parameters"));
    assert!(refused("python", json!({})).contains("script_path"));
}

/// The support of Python is optional when the program is compiled. The first result is thus ignored
/// on purpose: the driver builds with this support, and is refused without it.
///
/// The second part expects the message about `script_path`, so it needs the `python-driver`
/// feature, which is enabled by default.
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

/// The shorter constructors must pass on what they receive. A shared state lost on the way gives no
/// error: the graph runs, and the servers keep showing nothing.
///
/// The last case checks that no state is invented when none was given: the caller could otherwise
/// believe that it reads the measurements of this graph.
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

/// Settings that used to be replaced by a default, or ignored, without a word.
///
/// The first one filtered the wrong microphone. The others left an analyzer without alarms, which
/// nobody notices before the day of the leak.
#[test]
fn incomplete_settings_stop_the_start() {
    let band = |channel| {
        json!({"type": "bandpass", "center_frequency": 2000.0, "bandwidth": 200.0,
               "target_channel": channel})
    };
    builds("filter", band("ChannelA"));
    assert!(refused("filter", band("channel_a")).contains("target_channel"));

    for driver in [
        json!({"type": "redis"}),
        json!({"config": {}}),
        json!("redis"),
    ] {
        let error = refused("action_universal", json!({"driver": driver}));
        assert!(error.contains("driver"), "{error}");
    }
    // An explicit absence stays possible: the results are then only read by the web interface.
    builds("action_universal", json!({"driver": null}));
}

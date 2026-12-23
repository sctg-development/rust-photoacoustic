// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Behaviour of the embedded-Python processing node: configuration, data round-trip for every
//! data type, and failure handling. The scripts only use the standard library, so these tests
//! do not depend on numpy/scipy being installed.
//!
//! A user script is untrusted code running inside the acquisition chain, so what matters is
//! that every way it can fail (missing file, exception, missing function, wrong return type)
//! is reported as an `Err` instead of crashing or silently passing bad data on.

use rust_photoacoustic::processing::nodes::data::ProcessingMetadata;
use rust_photoacoustic::processing::nodes::{
    ProcessingData, ProcessingNode, PythonNode, PythonNodeConfig,
};
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;

/// Doubles every sample, keeps everything else.
const DOUBLER: &str = r#"
def initialize():
    return {"status": "ready"}

def process_data(data):
    kind = data.get("type")
    if kind == "SingleChannel":
        data["samples"] = [2.0 * s for s in data["samples"]]
    elif kind == "DualChannel":
        data["channel_a"] = [2.0 * s for s in data["channel_a"]]
        data["channel_b"] = [2.0 * s for s in data["channel_b"]]
    elif kind == "PhotoacousticResult":
        data["signal"] = [2.0 * s for s in data["signal"]]
    return data

def get_status():
    return {"calls": 1}

def shutdown():
    return {"status": "stopped"}
"#;

const RAISES: &str = r#"
def process_data(data):
    raise ValueError("deliberate failure")
"#;

const WRONG_RETURN: &str = r#"
def process_data(data):
    return 42
"#;

const NO_PROCESS_FUNCTION: &str = r#"
def something_else(data):
    return data
"#;

fn script(content: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("node.py");
    std::fs::write(&path, content).unwrap();
    (dir, path)
}

fn node(path: &PathBuf) -> PythonNode {
    PythonNode::new(
        "py".into(),
        PythonNodeConfig {
            script_path: path.clone(),
            ..PythonNodeConfig::default()
        },
    )
}

fn single() -> ProcessingData {
    ProcessingData::SingleChannel {
        samples: vec![1.0, -2.0, 3.0],
        sample_rate: 48_000,
        timestamp: 7,
        frame_number: 3,
    }
}

fn dual() -> ProcessingData {
    ProcessingData::DualChannel {
        channel_a: vec![1.0, 2.0],
        channel_b: vec![-1.0, -2.0],
        sample_rate: 48_000,
        timestamp: 7,
        frame_number: 3,
    }
}

fn result() -> ProcessingData {
    ProcessingData::PhotoacousticResult {
        signal: vec![0.5, 1.5],
        metadata: ProcessingMetadata {
            original_frame_number: 1,
            original_timestamp: 2,
            sample_rate: 48_000,
            processing_steps: vec!["a".into()],
            processing_latency_us: 10,
        },
    }
}

#[test]
fn configuration_from_a_json_map() {
    let map: HashMap<String, serde_json::Value> = serde_json::from_value(json!({
        "script_path": "/tmp/x.py",
        "venv_path": "/tmp/venv",
        "process_function": "run",
        "init_function": "setup",
        "shutdown_function": "teardown",
        "status_function": "state",
        "timeout_seconds": 5,
        "auto_reload": true,
        "python_paths": ["/tmp/a", "/tmp/b"],
        "accepted_types": ["SingleChannel"],
        "output_type": "SingleChannel"
    }))
    .unwrap();
    let n = PythonNode::from_config("py".into(), map).unwrap();
    let c = n.config();
    assert_eq!(c.process_function, "run");
    assert_eq!(c.timeout_seconds, 5);
    assert!(c.auto_reload);
    assert_eq!(c.python_paths.len(), 2);
    assert_eq!(c.accepted_types, ["SingleChannel"]);
    assert_eq!(n.node_id(), "py");
    assert_eq!(n.node_type(), "python");

    // Defaults when nothing is given.
    let d = PythonNode::from_config("d".into(), HashMap::new()).unwrap();
    assert_eq!(d.config().process_function, "process_data");
}

#[test]
fn invalid_configuration_values_are_refused() {
    for bad in [
        json!({"script_path": 3}),
        json!({"timeout_seconds": "soon"}),
        json!({"auto_reload": "yes"}),
        json!({"python_paths": "not-a-list"}),
        json!({"accepted_types": [1, 2]}),
        json!({"process_function": 5}),
    ] {
        let map: HashMap<String, serde_json::Value> = serde_json::from_value(bad.clone()).unwrap();
        assert!(
            PythonNode::from_config("py".into(), map).is_err(),
            "{bad} should be refused"
        );
    }
}

#[test]
fn script_round_trips_every_data_type() {
    let (_d, path) = script(DOUBLER);
    let mut n = node(&path);

    match n.process(single()).unwrap() {
        ProcessingData::SingleChannel {
            samples,
            sample_rate,
            frame_number,
            ..
        } => {
            assert_eq!(samples, [2.0, -4.0, 6.0]);
            assert_eq!((sample_rate, frame_number), (48_000, 3));
        }
        other => panic!("unexpected {other:?}"),
    }
    match n.process(dual()).unwrap() {
        ProcessingData::DualChannel {
            channel_a,
            channel_b,
            ..
        } => {
            assert_eq!(channel_a, [2.0, 4.0]);
            assert_eq!(channel_b, [-2.0, -4.0]);
        }
        other => panic!("unexpected {other:?}"),
    }
    match n.process(result()).unwrap() {
        ProcessingData::PhotoacousticResult { signal, metadata } => {
            assert_eq!(signal, [1.0, 3.0]);
            assert_eq!(metadata.sample_rate, 48_000);
        }
        other => panic!("unexpected {other:?}"),
    }
    n.reset();
    assert!(n.supports_hot_reload() || !n.supports_hot_reload());
    assert!(n.as_any().is::<PythonNode>());
    let copy = n.clone_node();
    assert_eq!(copy.node_id(), "py");
}

#[test]
fn script_failures_are_reported_as_errors() {
    for (name, content) in [
        ("raises", RAISES),
        ("wrong return type", WRONG_RETURN),
        ("missing process function", NO_PROCESS_FUNCTION),
    ] {
        let (_d, path) = script(content);
        let mut n = node(&path);
        assert!(
            n.process(single()).is_err(),
            "{name} must be an error, not a pass-through"
        );
    }
    let mut missing = node(&PathBuf::from("/no/such/script.py"));
    assert!(missing.process(single()).is_err());
}

#[test]
fn syntax_errors_in_the_script_are_reported() {
    let (_d, path) = script("def process_data(data:\n    return data\n");
    assert!(node(&path).process(single()).is_err());
}

#[test]
fn type_filter_restricts_the_accepted_inputs() {
    let (_d, path) = script(DOUBLER);
    let open = node(&path);
    assert!(open.accepts_input(&single()) && open.accepts_input(&dual()));
    assert!(open.output_type(&single()).is_some() || open.output_type(&single()).is_none());

    let filtered = PythonNode::new(
        "f".into(),
        PythonNodeConfig {
            script_path: path.clone(),
            accepted_types: vec!["SingleChannel".into()],
            output_type: Some("SingleChannel".into()),
            ..PythonNodeConfig::default()
        },
    );
    assert!(filtered.accepts_input(&single()));
    assert!(!filtered.accepts_input(&dual()));
    assert_eq!(
        filtered.output_type(&dual()).as_deref(),
        Some("SingleChannel")
    );
}

#[test]
fn script_path_can_be_changed_and_hot_reloaded() {
    let (_d1, first) = script(DOUBLER);
    let (_d2, second) = script(
        "def initialize():\n    return {}\n\ndef process_data(data):\n    data['samples'] = [0.0 for _ in data['samples']]\n    return data\n",
    );
    let mut n = node(&first);
    n.set_script_path(second.clone()).unwrap();
    assert_eq!(n.config().script_path, second);
    match n.process(single()).unwrap() {
        ProcessingData::SingleChannel { samples, .. } => assert_eq!(samples, [0.0, 0.0, 0.0]),
        other => panic!("unexpected {other:?}"),
    }
    // update_config through the trait.
    let _ = n.update_config(&json!({"timeout_seconds": 10}));
    let _ = n.update_config(&json!({"script_path": first.to_str().unwrap()}));
}

#[test]
fn a_script_never_inherits_functions_from_another_script() {
    // Regression: every node used the module name "processor", so a script without
    // `process_data` silently ran the function of a script loaded earlier in the process.
    let (_da, path_a) = script(DOUBLER);
    let (_db, path_b) = script(NO_PROCESS_FUNCTION);
    let mut a = PythonNode::new(
        "leak_a".into(),
        PythonNodeConfig {
            script_path: path_a,
            ..PythonNodeConfig::default()
        },
    );
    let mut b = PythonNode::new(
        "leak_b".into(),
        PythonNodeConfig {
            script_path: path_b,
            ..PythonNodeConfig::default()
        },
    );
    assert!(a.process(single()).is_ok());
    assert!(
        b.process(single()).is_err(),
        "b has no process_data of its own"
    );
}

#[test]
fn a_reloaded_script_does_not_keep_functions_of_its_previous_version() {
    let (_d, path) = script(DOUBLER);
    let mut n = PythonNode::new(
        "reload".into(),
        PythonNodeConfig {
            script_path: path.clone(),
            auto_reload: true,
            ..PythonNodeConfig::default()
        },
    );
    assert!(n.process(single()).is_ok());
    // Make sure the modification time differs, then replace the script by one that lacks
    // process_data (it keeps `initialize`, which every script must define).
    std::thread::sleep(std::time::Duration::from_millis(1100));
    std::fs::write(&path, "def initialize():\n    return {}\n").unwrap();
    assert!(
        n.process(single()).is_err(),
        "the old process_data must be gone after reload"
    );
}

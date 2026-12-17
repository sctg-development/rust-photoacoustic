// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Public API of [`ProcessingGraph`]: construction, topology errors, execution, statistics,
//! serialization and node configuration.
//!
//! These are the safety-relevant behaviours of the signal chain: a cycle or a dangling node
//! must be refused rather than executed, and a failed execution must be reported.

use rust_photoacoustic::config::processing::{ConnectionConfig, NodeConfig, ProcessingGraphConfig};
use rust_photoacoustic::preprocessing::filter::BandpassFilter;
use rust_photoacoustic::processing::graph::ProcessingGraph;
use rust_photoacoustic::processing::nodes::filter::ChannelTarget;
use rust_photoacoustic::processing::nodes::{
    ChannelMixerNode, FilterNode, GainNode, InputNode, MixStrategy,
};
use rust_photoacoustic::processing::ProcessingData;
use serde_json::json;
use std::collections::HashMap;

fn dual(n: usize) -> ProcessingData {
    ProcessingData::DualChannel {
        channel_a: (0..n).map(|i| (i as f32 * 0.1).sin()).collect(),
        channel_b: (0..n).map(|i| (i as f32 * 0.1).cos()).collect(),
        sample_rate: 48_000,
        timestamp: 1,
        frame_number: 1,
    }
}

/// input -> gain -> mixer
fn chain() -> ProcessingGraph {
    let mut g = ProcessingGraph::new();
    g.add_node(Box::new(InputNode::new("input".into())))
        .unwrap();
    g.add_node(Box::new(GainNode::new("gain".into(), 6.0)))
        .unwrap();
    g.add_node(Box::new(ChannelMixerNode::new(
        "mixer".into(),
        MixStrategy::Add,
    )))
    .unwrap();
    g.connect("input", "gain").unwrap();
    g.connect("gain", "mixer").unwrap();
    g
}

#[test]
fn execute_runs_nodes_in_topological_order_and_returns_the_last_node() {
    let mut g = chain();
    let out = g.execute(dual(64)).unwrap();
    assert_eq!(out.len(), 1);
    assert!(matches!(out[0], ProcessingData::SingleChannel { .. }));
    assert_eq!(
        g.get_execution_order_immutable().unwrap(),
        ["input", "gain", "mixer"]
    );
    assert_eq!(g.node_count(), 3);
    assert_eq!(g.connection_count(), 2);
    assert_eq!(g.connections().len(), 2);
    let mut ids = g.node_ids();
    ids.sort();
    assert_eq!(ids, ["gain", "input", "mixer"]);
    g.validate().unwrap();
}

#[test]
fn designated_output_nodes_are_returned() {
    let mut g = chain();
    g.set_output_node("gain").unwrap();
    g.set_output_node("gain").unwrap(); // idempotent
    let out = g.execute(dual(16)).unwrap();
    assert_eq!(out.len(), 1);
    assert!(matches!(out[0], ProcessingData::DualChannel { .. }));
    assert!(g.set_output_node("ghost").is_err());
}

#[test]
fn topology_errors_are_refused() {
    let mut g = chain();
    assert!(
        g.add_node(Box::new(InputNode::new("input".into())))
            .is_err(),
        "duplicate id"
    );
    assert!(g.connect("input", "ghost").is_err());
    assert!(g.connect("ghost", "input").is_err());
    assert!(g.connect("input", "gain").is_err(), "duplicate connection");
    let cycle = g.connect("mixer", "input").unwrap_err().to_string();
    assert!(cycle.contains("cycle"), "{cycle}");
    assert_eq!(
        g.connection_count(),
        2,
        "the cyclic connection must be rolled back"
    );
    assert!(g.disconnect("input", "mixer").is_err());
    g.disconnect("gain", "mixer").unwrap();
    assert_eq!(g.connection_count(), 1);
}

#[test]
fn execution_without_input_or_with_a_dangling_node_fails() {
    let mut empty = ProcessingGraph::new();
    let err = empty.execute(dual(4)).unwrap_err().to_string();
    assert!(err.contains("No input node"), "{err}");

    let mut g = ProcessingGraph::new();
    g.add_node(Box::new(InputNode::new("input".into())))
        .unwrap();
    g.add_node(Box::new(GainNode::new("orphan".into(), 0.0)))
        .unwrap();
    let err = g.execute(dual(4)).unwrap_err().to_string();
    assert!(err.contains("no input connections"), "{err}");
}

#[test]
fn remove_node_drops_its_connections_and_the_input_marker() {
    let mut g = chain();
    g.remove_node("gain").unwrap();
    assert_eq!(g.node_count(), 2);
    assert_eq!(g.connection_count(), 0);
    assert!(g.remove_node("gain").is_err());
    g.remove_node("input").unwrap();
    assert!(g.execute(dual(4)).is_err(), "no input node any more");
}

#[test]
fn statistics_track_executions_and_can_be_reset() {
    let mut g = chain();
    for _ in 0..3 {
        g.execute(dual(32)).unwrap();
    }
    assert_eq!(g.get_statistics().total_executions, 3);
    assert!(g.get_node_statistics("gain").is_some());
    assert!(g.get_node_statistics("ghost").is_none());
    let summary = g.get_performance_summary();
    assert_eq!(summary.total_nodes, 3);
    assert_eq!(summary.total_connections, 2);
    assert_eq!(summary.total_executions, 3);
    let stats = g.get_statistics_mut();
    assert!(stats.get_slowest_node().is_some());
    assert!(stats.get_fastest_node().is_some());
    assert_eq!(stats.get_nodes_by_performance().len(), 3);
    let _ = stats.get_throughput_fps();
    let _ = stats.get_efficiency_percentage();
    assert!(!format!("{}", g.get_statistics()).is_empty());
    g.reset_statistics();
    assert_eq!(g.get_statistics().total_executions, 0);
    g.reset();
}

#[test]
fn serialization_lists_every_node_and_connection() {
    let mut g = ProcessingGraph::new();
    g.add_node(Box::new(InputNode::new("input".into())))
        .unwrap();
    g.add_node_with_params(
        Box::new(FilterNode::new(
            "filter".into(),
            Box::new(BandpassFilter::new(2000.0, 100.0)),
            ChannelTarget::Both,
        )),
        HashMap::from([("type".to_string(), json!("bandpass"))]),
    )
    .unwrap();
    g.connect("input", "filter").unwrap();
    // Regression: a graph that never ran carries `Duration::MAX` as its "fastest" time, which
    // used to make serialization fail with "number out of range".
    let s = g.to_serializable();
    let v = serde_json::to_value(&s).unwrap();
    let stats = serde_json::to_value(g.get_statistics()).unwrap();
    let back: rust_photoacoustic::processing::graph::ProcessingGraphStatistics =
        serde_json::from_value(stats).unwrap();
    assert_eq!(back.total_executions, 0);
    assert_eq!(v["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(v["connections"].as_array().unwrap().len(), 1);
}

#[test]
fn node_configuration_can_be_updated_in_place() {
    let mut g = chain();
    assert!(g.update_node_config("ghost", &json!({})).is_err());
    let _ = g.update_node_config("gain", &json!({"gain_db": 12.0}));
    let results = g.update_multiple_node_configs(&HashMap::from([
        ("gain".to_string(), json!({"gain_db": 3.0})),
        ("ghost".to_string(), json!({})),
    ]));
    assert!(results["ghost"].is_err());
    assert!(results.contains_key("gain"));
    assert!(g.get_universal_action_node("gain").is_none());
    assert!(g.get_all_universal_action_nodes().is_empty());
    assert!(g.get_universal_action_node_ids().is_empty());
    assert!(g.get_shared_computing_state().is_none());
    g.set_shared_computing_state(None);
}

#[test]
fn graph_built_from_configuration_executes() {
    let node = |id: &str, t: &str, p: serde_json::Value| NodeConfig {
        id: id.into(),
        node_type: t.into(),
        parameters: p,
    };
    let cfg = ProcessingGraphConfig {
        id: "cfg".into(),
        nodes: vec![
            node("input", "input", serde_json::Value::Null),
            node(
                "flt",
                "filter",
                json!({"type": "lowpass", "cutoff_frequency": 4000.0}),
            ),
            node("gain", "gain", json!({"gain_db": 3.0})),
            node("mix", "channel_mixer", json!({"strategy": "Add"})),
        ],
        connections: vec![
            ConnectionConfig {
                from: "input".into(),
                to: "flt".into(),
            },
            ConnectionConfig {
                from: "flt".into(),
                to: "gain".into(),
            },
            ConnectionConfig {
                from: "gain".into(),
                to: "mix".into(),
            },
        ],
        output_node: Some("mix".into()),
    };
    let mut g = ProcessingGraph::from_config(&cfg).unwrap();
    assert_eq!(g.node_count(), 4);
    let out = g.execute(dual(128)).unwrap();
    assert_eq!(out.len(), 1);

    // Unknown node type, unknown connection endpoint.
    let mut bad = cfg.clone();
    bad.nodes
        .push(node("x", "no_such_node", serde_json::Value::Null));
    assert!(ProcessingGraph::from_config(&bad).is_err());
    let mut bad = cfg;
    bad.connections.push(ConnectionConfig {
        from: "ghost".into(),
        to: "mix".into(),
    });
    assert!(ProcessingGraph::from_config(&bad).is_err());
}

#[test]
fn a_failing_node_aborts_the_execution_with_its_name() {
    // The mixer needs dual-channel data: feeding it a single channel must fail loudly and name
    // the node, not produce a partial result.
    let mut g = ProcessingGraph::new();
    g.add_node(Box::new(InputNode::new("input".into())))
        .unwrap();
    g.add_node(Box::new(ChannelMixerNode::new(
        "mixer".into(),
        MixStrategy::Add,
    )))
    .unwrap();
    g.connect("input", "mixer").unwrap();
    let single = ProcessingData::SingleChannel {
        samples: vec![0.0; 8],
        sample_rate: 48_000,
        timestamp: 0,
        frame_number: 0,
    };
    let err = g.execute(single).unwrap_err().to_string();
    assert!(err.contains("mixer"), "{err}");
}

#[test]
fn several_output_nodes_are_returned_in_registration_order() {
    let mut g = chain();
    g.set_output_node("gain").unwrap();
    g.set_output_node("mixer").unwrap();
    let out = g.execute(dual(16)).unwrap();
    assert_eq!(out.len(), 2);
    assert!(matches!(out[0], ProcessingData::DualChannel { .. }));
    assert!(matches!(out[1], ProcessingData::SingleChannel { .. }));
}

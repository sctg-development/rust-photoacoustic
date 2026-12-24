// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Building filter nodes from a processing-graph configuration.
//!
//! Besides the happy paths, this guards a safety property: the Chebyshev and Cauer filter
//! types exposed by the schema must be rejected at build time, because their design
//! routine is `todo!()` in sci-rs and would otherwise panic the processing thread.

use rust_photoacoustic::config::processing::{NodeConfig, ProcessingGraphConfig};
use rust_photoacoustic::processing::graph::{ProcessingGraph, UNSUPPORTED_FILTER_TYPES};
use serde_json::{json, Value};

fn graph_with_filter(parameters: Value) -> ProcessingGraphConfig {
    ProcessingGraphConfig {
        id: "g".to_string(),
        nodes: vec![
            NodeConfig {
                id: "input".to_string(),
                node_type: "input".to_string(),
                parameters: Value::Null,
            },
            NodeConfig {
                id: "filter".to_string(),
                node_type: "filter".to_string(),
                parameters,
            },
        ],
        connections: vec![],
        output_node: None,
    }
}

fn build_error(parameters: Value) -> String {
    match ProcessingGraph::from_config(&graph_with_filter(parameters)) {
        Ok(_) => panic!("graph unexpectedly built"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn supported_filter_types_build() {
    for params in [
        json!({"type": "bandpass", "center_frequency": 2000.0, "bandwidth": 100.0}),
        json!({"type": "lowpass", "cutoff_frequency": 1000.0, "order": 2}),
        json!({"type": "highpass", "cutoff_frequency": 50.0}),
        json!({"type": "butter_bandpass", "center_frequency": 2000.0, "bandwidth": 100.0}),
        json!({"type": "butter_lowpass", "cutoff_frequency": 1000.0, "target_channel": "ChannelA"}),
        json!({"type": "butter_highpass", "cutoff_frequency": 50.0, "target_channel": "ChannelB"}),
        json!({"type": "butter_highpass", "cutoff_frequency": 50.0, "target_channel": "Both"}),
        json!({"type": "butter_highpass", "cutoff_frequency": 50.0, "target_channel": "bogus"}),
    ] {
        ProcessingGraph::from_config(&graph_with_filter(params.clone()))
            .unwrap_or_else(|e| panic!("{params} should build: {e}"));
    }
}

#[test]
fn chebyshev_and_cauer_filters_are_rejected_with_a_clear_error() {
    for t in UNSUPPORTED_FILTER_TYPES {
        let msg = build_error(json!({
            "type": t,
            "center_frequency": 2000.0,
            "bandwidth": 100.0,
            "cutoff_frequency": 1000.0
        }));
        assert!(
            msg.contains("not supported") && msg.contains(t),
            "{t}: {msg}"
        );
    }
}

#[test]
fn missing_or_invalid_parameters_are_reported() {
    for (params, expected) in [
        (json!({"type": "bandpass"}), "center_frequency"),
        (
            json!({"type": "bandpass", "center_frequency": 1.0}),
            "bandwidth",
        ),
        (json!({"type": "lowpass"}), "cutoff_frequency"),
        (json!({"type": "highpass"}), "cutoff_frequency"),
        (json!({"type": "butter_bandpass"}), "center_frequency"),
        (
            json!({"type": "butter_bandpass", "center_frequency": 1.0}),
            "bandwidth",
        ),
        (json!({"type": "butter_lowpass"}), "cutoff_frequency"),
        (json!({"type": "butter_highpass"}), "cutoff_frequency"),
        (json!({"type": "no_such_filter"}), "Unknown filter type"),
        (json!({}), "'type'"),
        (json!("not an object"), "requires parameters"),
    ] {
        let msg = build_error(params.clone());
        assert!(msg.contains(expected), "{params}: {msg}");
    }
}

/// A wrong order is a mistake in the file: it must be reported, not stop the program (odd order)
/// nor be replaced silently by the default value.
#[test]
fn wrong_filter_orders_are_reported() {
    for (kind, order) in [
        ("bandpass", json!(3)),
        ("bandpass", json!(0)),
        ("lowpass", json!(0)),
        ("highpass", json!(-1)),
        ("butter_lowpass", json!(21)),
        ("butter_bandpass", json!("four")),
    ] {
        let error = build_error(json!({
            "type": kind, "order": order,
            "center_frequency": 2000.0, "bandwidth": 100.0, "cutoff_frequency": 1000.0,
        }));
        assert!(error.contains("'order'"), "{kind} {order}: {error}");
    }
    // The band would start below 0 Hz.
    let error = build_error(
        json!({"type": "butter_bandpass", "center_frequency": 100.0, "bandwidth": 300.0}),
    );
    assert!(error.contains("does not exist"), "{error}");
}

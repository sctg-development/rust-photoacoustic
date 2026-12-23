// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Changing a setting that a node cannot apply while it runs, such as the type of a filter, makes
//! the consumer build a new processing graph. The new graph must take the place of the old one for
//! everybody: the measurements still reach Modbus and the web interface, and the audio streams are
//! still found by their name.
//!
//! A graph built without these links would work without any error while the displayed
//! concentration stays frozen: the most dangerous failure of a gas analyzer.

use rust_photoacoustic::acquisition::{AudioFrame, SharedAudioStream};
use rust_photoacoustic::config::processing::{ConnectionConfig, NodeConfig, ProcessingGraphConfig};
use rust_photoacoustic::config::Config;
use rust_photoacoustic::processing::computing_nodes::{ComputingSharedData, SharedComputingState};
use rust_photoacoustic::processing::consumer::ProcessingConsumer;
use rust_photoacoustic::processing::graph::ProcessingGraph;
use rust_photoacoustic::processing::nodes::StreamingNodeRegistry;
use rust_photoacoustic::visualization::shared_state::SharedVisualizationState;
use serde_json::{json, Value};
use std::f32::consts::TAU;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

/// Smallest graph with the two kinds of links: `streaming` uses the registry of the audio streams,
/// `computing_peak_finder` the shared measurements. The filter is the node that will change.
fn graph_config(streaming: bool) -> ProcessingGraphConfig {
    let node = |id: &str, node_type: &str, parameters: Value| NodeConfig {
        id: id.into(),
        node_type: node_type.into(),
        parameters,
    };
    let mut nodes = vec![
        node("input", "input", Value::Null),
        node(
            "select",
            "channel_selector",
            json!({"target_channel": "ChannelA"}),
        ),
        node("filter", "filter", band("bandpass")),
        node(
            "peak",
            "computing_peak_finder",
            json!({"frequency_min": 1500.0, "frequency_max": 2500.0, "detection_threshold": 0.01}),
        ),
    ];
    if streaming {
        nodes.push(node("live", "streaming", Value::Null));
    }
    let connections = nodes
        .windows(2)
        .map(|pair| ConnectionConfig {
            from: pair[0].id.clone(),
            to: pair[1].id.clone(),
        })
        .collect();
    ProcessingGraphConfig {
        id: "test".into(),
        nodes,
        connections,
        output_node: None,
    }
}

/// Parameters of a band-pass filter around the 2 kHz tone of the test.
///
/// The two types used here accept the same parameters, so only `type` changes: it is the case where
/// the running node could wrongly answer that it has applied the new configuration.
fn band(filter_type: &str) -> Value {
    json!({"type": filter_type, "center_frequency": 2000.0, "bandwidth": 400.0})
}

/// Waits for a condition instead of sleeping for a fixed time: quick on a workstation, and
/// tolerant on a loaded CI machine.
async fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(20), "timeout: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The shared measurements are what Modbus and the web interface read.
///
/// `true` when the peak finder has stored a result. A busy lock counts as "not yet".
fn measured(state: &SharedComputingState) -> bool {
    state
        .try_read()
        .is_ok_and(|s| s.peak_results.contains_key("peak"))
}

/// Runs a consumer, changes the type of the filter and checks what the new graph is linked to.
async fn change_the_filter(streaming: bool) {
    let mut config = Config::default();
    config.processing.default_graph = graph_config(streaming);
    // The two links under test. In the application, the web server holds the first one and the
    // Modbus server the second: neither is told that the graph has been replaced.
    let registry = StreamingNodeRegistry::new();
    let state: SharedComputingState = Arc::new(RwLock::new(ComputingSharedData::default()));
    let graph = ProcessingGraph::from_config_with_all_params(
        &config.processing.default_graph,
        Some(registry.clone()),
        &config.photoacoustic,
        Some(state.clone()),
    )
    .unwrap();
    let config = Arc::new(RwLock::new(config));
    let audio = Arc::new(SharedAudioStream::new(32));
    let mut consumer = ProcessingConsumer::new_with_visualization_state_and_config(
        audio.clone(),
        graph,
        Arc::new(SharedVisualizationState::new()),
        config.clone(),
    );
    // Started in the background, as the daemon does: the configuration is then the only way to
    // reach the running graph.
    let running = tokio::spawn(async move { consumer.start().await });
    // Endless acquisition of a pure tone, stopped with the test.
    let source = tokio::spawn(async move {
        // Real frames carry an increasing number: the consumer may use it to detect a loss.
        let mut n = 0;
        loop {
            n += 1;
            let tone: Vec<f32> = (0..2048)
                .map(|i| (i as f32 * TAU * 2000.0 / 48_000.0).sin())
                .collect();
            let _ = audio
                .publish(AudioFrame::new(tone.clone(), tone, 48_000, n))
                .await;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    wait_for("first measurement", || measured(&state)).await;
    // The consumer compares the configuration every second, from a first copy taken at its start:
    // a change made before this copy would not be seen as one.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let first_stream = registry.get_uuid_by_string_id("live");
    assert_eq!(first_stream.is_some(), streaming);

    config.write().await.processing.default_graph.nodes[2].parameters = band("butter_bandpass");
    if streaming {
        // Each graph registers its own stream: another identifier proves that the graph is new.
        wait_for("stream of the new graph", || {
            registry
                .get_uuid_by_string_id("live")
                .is_some_and(|id| Some(id) != first_stream)
        })
        .await;
    } else {
        // Nothing visible from here tells that the graph was replaced: wait for two comparisons
        // of the configuration, one second apart.
        tokio::time::sleep(Duration::from_millis(2500)).await;
    }
    // A measurement alone proves nothing, it may date from before the change.
    // The old results are erased: only the graph now running can write new ones.
    *state.write().await = ComputingSharedData::default();
    wait_for("measurement of the new graph", || measured(&state)).await;
    if streaming {
        // Read again once the old graph is gone: it must not take the new stream with it.
        let id = registry
            .get_uuid_by_string_id("live")
            .expect("stream still known by its name");
        assert!(registry.get_stream(&id).is_some());
        assert_eq!(
            registry.len(),
            1,
            "stream of the old graph still registered"
        );
    }
    // Neither task ends by itself: the acquisition is endless and the consumer waits for frames.
    source.abort();
    running.abort();
}

/// With an audio stream, as in the example configuration: the new graph could not be built at all,
/// and the change was only reported in the log. The operator saw the new setting in the interface
/// while the analyzer kept the old one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rebuilt_graph_keeps_streams_and_measurements() {
    change_the_filter(true).await;
}

/// Without a stream, the new graph was built, but the consumer then waited forever for a lock that
/// it already held: the whole analyzer stopped measuring, until it was restarted by hand.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rebuilt_graph_without_stream_keeps_measurements() {
    change_the_filter(false).await;
}

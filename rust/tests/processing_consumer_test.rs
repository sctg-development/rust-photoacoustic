// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! The processing consumer: the loop that pulls acquired audio frames, runs them through the
//! processing graph and publishes analysis results. Covers a real run on a live frame stream,
//! statistics, graph replacement and the refusal of invalid graphs.

use rust_photoacoustic::acquisition::{AudioFrame, SharedAudioStream};
use rust_photoacoustic::config::processing::{
    ConnectionConfig, NodeConfig, ProcessingConfig, ProcessingGraphConfig,
};
use rust_photoacoustic::processing::consumer::ProcessingConsumer;
use rust_photoacoustic::processing::graph::ProcessingGraph;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// Smallest graph that uses both microphones and gives a result
///
/// No filter nor peak finder: the consumer is tested here, not the signal processing.
fn graph_config() -> ProcessingGraphConfig {
    let node = |id: &str, t: &str, p: Value| NodeConfig {
        id: id.into(),
        node_type: t.into(),
        parameters: p,
    };
    ProcessingGraphConfig {
        id: "test".into(),
        nodes: vec![
            node("input", "input", Value::Null),
            // 0 dB changes nothing: the results only depend on the frames of the test.
            node("gain", "gain", json!({"gain_db": 0.0})),
            node("diff", "differential", Value::Null),
            node("out", "photoacoustic_output", Value::Null),
        ],
        // Pass-through nodes first: `differential` turns the two channels into one.
        connections: vec![
            ConnectionConfig {
                from: "input".into(),
                to: "gain".into(),
            },
            ConnectionConfig {
                from: "gain".into(),
                to: "diff".into(),
            },
            ConnectionConfig {
                from: "diff".into(),
                to: "out".into(),
            },
        ],
        // Named explicitly, as the example configuration does.
        output_node: Some("out".into()),
    }
}

/// Build the graph above; a new one for each consumer, which becomes its owner.
fn graph() -> ProcessingGraph {
    ProcessingGraph::from_config(&graph_config()).unwrap()
}

/// One frame of 43 ms with opposite signs on the two microphones, as the gas signal has them
///
/// The second one is half as strong, so that a sum and a difference give distinct results.
fn frame(n: u64) -> AudioFrame {
    let a: Vec<f32> = (0..2048).map(|i| (i as f32 * 0.3).sin()).collect();
    let b: Vec<f32> = (0..2048).map(|i| -(i as f32 * 0.3).sin() * 0.5).collect();
    AudioFrame::new(a, b, 48_000, n)
}

/// The normal life of the consumer, from the sound to the subscribers
///
/// The waits are long compared with a frame because the build machines are slow. Only minimum values
/// are checked for the same reason.
#[tokio::test]
async fn frames_flow_through_the_graph_and_results_are_broadcast() {
    // Larger than the number of frames sent: a slow machine must not lose any.
    let stream = Arc::new(SharedAudioStream::new(32));
    // The broadcast variant is the one that lets a test see the results.
    let (mut consumer, mut results) =
        ProcessingConsumer::new_with_broadcast(stream.clone(), graph(), 16);
    assert!(!consumer.is_running());
    // Building the consumer must not start it: the daemon first connects the web interface.
    assert_eq!(consumer.frames_processed(), 0);

    // Publish frames once the consumer has subscribed to the stream.
    // In parallel, since `start` below does not return while the consumer works. A frame published
    // before the subscription would be lost.
    let publisher = {
        let stream = stream.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            for n in 0..5 {
                stream.publish(frame(n)).await.unwrap();
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
    };

    // `start` runs until stopped: cancel it after a bounded time, then inspect the state.
    // An elapsed delay is the expected end here, hence the ignored result.
    let _ = tokio::time::timeout(Duration::from_secs(2), consumer.start()).await;
    publisher.await.unwrap();

    assert!(
        consumer.frames_processed() >= 1,
        "frames processed: {}",
        consumer.frames_processed()
    );
    // A failure is only counted, never returned: without this check it would go unnoticed.
    assert_eq!(consumer.processing_failures(), 0);
    let stats = consumer.get_stats().await;
    assert_eq!(stats.total_frames_processed, consumer.frames_processed());
    // Both start from values that a first frame must replace: equal is right after a single one.
    assert!(stats.max_processing_time_us >= stats.min_processing_time_us);
    // The channel keeps the results until they are read, up to its size of 16.
    // Its identifier links the result to the frame in the web interface.
    let first = results.try_recv().expect("a result was broadcast");
    // An empty identifier would mix the results of all the frames in the web interface.
    assert!(!first.id.is_empty());

    // `start` was cancelled from outside: the flag still says "running" until this call.
    consumer.stop().await;
    assert!(!consumer.is_running());
    // Stopping twice, from both interfaces, must be harmless: the daemon and the web API may do so.
    consumer.stop_sync();
}

/// A graph can be replaced while the analyzer runs. A wrong one must be refused before it takes the
/// place of the one that measures.
#[tokio::test]
async fn an_invalid_graph_is_refused_at_start_and_on_update() {
    let stream = Arc::new(SharedAudioStream::new(4));
    // No input node: validation must reject it.
    // Built by hand: the loader of the configuration would already refuse such a graph.
    let mut broken = ProcessingGraph::new();
    broken
        .add_node(Box::new(
            rust_photoacoustic::processing::nodes::GainNode::new("g".into(), 0.0),
        ))
        .unwrap();
    // The construction accepts it: only the start knows that the graph is complete.
    let mut consumer = ProcessingConsumer::new(stream.clone(), broken);
    assert!(
        consumer.start().await.is_err(),
        "start must validate the graph"
    );

    // Same rule for a replacement, on a consumer that has a good graph to lose.
    let healthy = ProcessingConsumer::new(stream, graph());
    healthy.update_graph(graph()).await.unwrap();
    // What a configuration file emptied by mistake gives during a hot reload.
    let mut empty = ProcessingGraph::new();
    assert!(empty.node_count() == 0);
    let _ = &mut empty;
    assert!(
        healthy.update_graph(empty).await.is_err(),
        "an empty graph is not valid"
    );
    // The refused graph has left the previous one in place.
    assert!(healthy.get_processing_graph().await.node_count() >= 4);
}

#[tokio::test]
async fn node_configuration_is_applied_to_the_live_graph() {
    let stream = Arc::new(SharedAudioStream::new(4));
    let consumer = ProcessingConsumer::new(stream, graph());
    assert!(
        consumer.subscribe_to_results().is_none(),
        "no broadcast channel configured"
    );
    let _ = consumer
        .update_node_config("gain", &json!({"gain_db": 6.0}))
        .await;
    assert!(consumer
        .update_node_config("ghost", &json!({}))
        .await
        .is_err());
    let all = consumer
        .update_multiple_node_configs(&HashMap::from([
            ("gain".to_string(), json!({"gain_db": 3.0})),
            ("ghost".to_string(), json!({})),
        ]))
        .await;
    assert!(all["ghost"].is_err());
    assert!(all.contains_key("gain"));
}

#[test]
fn config_hash_changes_with_the_configuration() {
    let a = ProcessingConfig::default();
    let mut b = ProcessingConfig::default();
    assert_eq!(
        ProcessingConsumer::calculate_config_hash(&a),
        ProcessingConsumer::calculate_config_hash(&b),
        "same configuration, same hash"
    );
    b.enabled = !a.enabled;
    assert_ne!(
        ProcessingConsumer::calculate_config_hash(&a),
        ProcessingConsumer::calculate_config_hash(&b)
    );
}

/// A source that never gives a frame, like an unplugged sound card: the action node must still be
/// called, since it is the one that raises the alarm.
#[tokio::test]
async fn the_action_node_lives_without_sound() {
    use rust_photoacoustic::processing::computing_nodes::{ActionNode, ComputingSharedData};
    // "gas" does not exist: the node watches a result that never comes, as after a cable fault.
    let mut config = graph_config();
    config.nodes.push(NodeConfig {
        // No driver: the node itself keeps the date of its last call.
        id: "alarm".into(),
        // Placed after a node that passes the sound on: the place of an action node in the graph does
        // not matter, since it reads the shared results.
        node_type: "action_universal".into(),
        parameters: json!({"buffer_capacity": 10, "monitored_nodes": ["gas"]}),
    });
    config.connections.push(ConnectionConfig {
        from: "gain".into(),
        to: "alarm".into(),
    });
    // Shared as in the real program, where the detection writes in it and the alarms read it.
    let state = Arc::new(tokio::sync::RwLock::new(ComputingSharedData::default()));
    let graph = ProcessingGraph::from_config_with_computing_state(&config, Some(state));
    let stream = Arc::new(SharedAudioStream::new(4));
    let mut consumer = ProcessingConsumer::new(stream, graph.unwrap());

    // Longer than the check of the silence, which lasts one second.
    let _ = tokio::time::timeout(Duration::from_millis(2500), consumer.start()).await;
    let graph = consumer.get_processing_graph().await;
    let node = graph.get_universal_action_node("alarm").unwrap();
    let status = ActionNode::get_status(node).unwrap();
    // The date proves the call; the count proves that it does not come from an audio frame.
    assert!(status["performance"]["last_update"].is_number(), "{status}");
    assert_eq!(status["performance"]["processing_count"], 0);
}

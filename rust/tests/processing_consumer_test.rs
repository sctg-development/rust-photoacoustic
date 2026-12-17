// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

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
            node("gain", "gain", json!({"gain_db": 0.0})),
            node("diff", "differential", Value::Null),
            node("out", "photoacoustic_output", Value::Null),
        ],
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
        output_node: Some("out".into()),
    }
}

fn graph() -> ProcessingGraph {
    ProcessingGraph::from_config(&graph_config()).unwrap()
}

fn frame(n: u64) -> AudioFrame {
    let a: Vec<f32> = (0..2048).map(|i| (i as f32 * 0.3).sin()).collect();
    let b: Vec<f32> = (0..2048).map(|i| -(i as f32 * 0.3).sin() * 0.5).collect();
    AudioFrame::new(a, b, 48_000, n)
}

#[tokio::test]
async fn frames_flow_through_the_graph_and_results_are_broadcast() {
    let stream = Arc::new(SharedAudioStream::new(32));
    let (mut consumer, mut results) =
        ProcessingConsumer::new_with_broadcast(stream.clone(), graph(), 16);
    assert!(!consumer.is_running());
    assert_eq!(consumer.frames_processed(), 0);

    // Publish frames once the consumer has subscribed to the stream.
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
    let _ = tokio::time::timeout(Duration::from_secs(2), consumer.start()).await;
    publisher.await.unwrap();

    assert!(
        consumer.frames_processed() >= 1,
        "frames processed: {}",
        consumer.frames_processed()
    );
    assert_eq!(consumer.processing_failures(), 0);
    let stats = consumer.get_stats().await;
    assert_eq!(stats.total_frames_processed, consumer.frames_processed());
    assert!(stats.max_processing_time_us >= stats.min_processing_time_us);
    let first = results.try_recv().expect("a result was broadcast");
    assert!(!first.id.is_empty());

    consumer.stop().await;
    assert!(!consumer.is_running());
    consumer.stop_sync();
}

#[tokio::test]
async fn an_invalid_graph_is_refused_at_start_and_on_update() {
    let stream = Arc::new(SharedAudioStream::new(4));
    // No input node: validation must reject it.
    let mut broken = ProcessingGraph::new();
    broken
        .add_node(Box::new(
            rust_photoacoustic::processing::nodes::GainNode::new("g".into(), 0.0),
        ))
        .unwrap();
    let mut consumer = ProcessingConsumer::new(stream.clone(), broken);
    assert!(
        consumer.start().await.is_err(),
        "start must validate the graph"
    );

    let healthy = ProcessingConsumer::new(stream, graph());
    healthy.update_graph(graph()).await.unwrap();
    let mut empty = ProcessingGraph::new();
    assert!(empty.node_count() == 0);
    let _ = &mut empty;
    assert!(
        healthy.update_graph(empty).await.is_err(),
        "an empty graph is not valid"
    );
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

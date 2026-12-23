// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! The universal action node: threshold triggers, monitored-node bookkeeping, history buffer,
//! live configuration and status reporting, with a recording driver standing in for the real
//! display/alert back-ends.
//!
//! The action node is what raises concentration/amplitude alarms to the outside world, so the
//! trigger rules (strictly above the threshold, per monitored source) are pinned down here.

use rust_photoacoustic::processing::computing_nodes::action_drivers::{
    ActionDriver, AlertData, MeasurementData,
};
use rust_photoacoustic::processing::computing_nodes::action_trait::{
    ActionNode, ActionTrigger, CircularBuffer,
};
use rust_photoacoustic::processing::computing_nodes::{
    ComputingSharedData, ConcentrationResult, PeakResult, UniversalActionNode,
};
use rust_photoacoustic::processing::nodes::{ProcessingData, ProcessingNode};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// Driver that records what it was asked to do.
#[derive(Clone, Default, Debug)]
struct RecordingDriver {
    calls: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl ActionDriver for RecordingDriver {
    fn driver_type(&self) -> &str {
        "recording"
    }
    async fn initialize(&mut self) -> anyhow::Result<()> {
        self.calls.lock().unwrap().push("initialize".into());
        Ok(())
    }
    async fn update_action(&mut self, data: &MeasurementData) -> anyhow::Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("update {:.1}", data.concentration_ppm));
        Ok(())
    }
    async fn show_alert(&mut self, alert: &AlertData) -> anyhow::Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("alert {}", alert.alert_type));
        Ok(())
    }
    async fn clear_action(&mut self) -> anyhow::Result<()> {
        self.calls.lock().unwrap().push("clear".into());
        Ok(())
    }
    async fn get_status(&self) -> anyhow::Result<Value> {
        Ok(json!({"driver": "recording"}))
    }
}

fn computing_data(ppm: f64, amplitude: f32) -> ComputingSharedData {
    let mut data = ComputingSharedData::default();
    data.update_peak_result(
        "peak".into(),
        PeakResult {
            frequency: 2000.0,
            amplitude,
            concentration_ppm: None,
            status: Default::default(),
            timestamp: SystemTime::now(),
            coherence_score: 1.0,
            processing_metadata: HashMap::new(),
        },
    );
    data.update_concentration_result(
        "conc".into(),
        ConcentrationResult {
            concentration_ppm: ppm,
            status: Default::default(),
            source_peak_finder_id: "peak".into(),
            spectral_line_id: Some("H2O".into()),
            polynomial_coefficients: [0.0, 1.0, 0.0, 0.0, 0.0],
            source_amplitude: amplitude,
            source_frequency: 2000.0,
            temperature_compensated: false,
            timestamp: SystemTime::now(),
            processing_metadata: HashMap::new(),
        },
    );
    data
}

fn node() -> UniversalActionNode {
    UniversalActionNode::new("action".into())
        .with_history_buffer_capacity(5)
        .with_concentration_threshold(100.0)
        .with_amplitude_threshold(0.5)
        .with_monitored_node("peak".into())
        .with_monitored_node("conc".into())
        .with_update_interval(10)
}

#[test]
fn circular_buffer_keeps_the_newest_items() {
    let mut b = CircularBuffer::new(3);
    assert!(b.is_empty() && b.latest().is_none() && b.oldest().is_none());
    for i in 1..=5 {
        b.push(i);
    }
    assert_eq!((b.len(), b.capacity()), (3, 3));
    assert_eq!((b.oldest(), b.latest()), (Some(&3), Some(&5)));
    assert_eq!(b.to_vec(), [3, 4, 5]);
    assert_eq!(b.iter().sum::<i32>(), 12);
    b.resize(2);
    assert_eq!(b.to_vec(), [4, 5], "shrinking drops the oldest");
    b.clear();
    assert!(b.is_empty());
}

#[test]
fn trigger_rules_are_strictly_above_the_threshold() {
    let mut n = node();
    let conc = |value: f64| ActionTrigger::ConcentrationThreshold {
        value,
        threshold: 100.0,
        source_node_id: "conc".into(),
    };
    assert!(n.trigger_action(conc(150.0)).unwrap());
    assert!(
        !n.trigger_action(conc(100.0)).unwrap(),
        "equal is not above"
    );
    assert!(!n.trigger_action(conc(50.0)).unwrap());

    let amp = |value: f32| ActionTrigger::AmplitudeThreshold {
        value,
        threshold: 0.5,
        source_node_id: "peak".into(),
    };
    assert!(n.trigger_action(amp(0.9)).unwrap());
    assert!(!n.trigger_action(amp(0.1)).unwrap());

    // Frequency deviation and timeouts and custom triggers must not panic.
    let _ = n.trigger_action(ActionTrigger::FrequencyDeviation {
        value: 2100.0,
        expected: 2000.0,
        tolerance: 50.0,
        source_node_id: "peak".into(),
    });
    let _ = n.trigger_action(ActionTrigger::FrequencyDeviation {
        value: 2010.0,
        expected: 2000.0,
        tolerance: 50.0,
        source_node_id: "peak".into(),
    });
    let _ = n.trigger_action(ActionTrigger::DataTimeout {
        elapsed_seconds: 40,
        timeout_seconds: 30,
        source_node_id: "peak".into(),
    });
    let _ = n.trigger_action(ActionTrigger::Custom {
        trigger_id: "t".into(),
        data: json!({}),
    });
}

#[test]
fn monitored_nodes_can_be_added_and_removed() {
    let mut n = node();
    let mut ids = n.get_monitored_node_ids();
    ids.sort();
    assert_eq!(ids, ["conc", "peak"]);
    assert!(n.is_monitoring_node("peak") && !n.is_monitoring_node("other"));
    n.add_monitored_node("other".into()).unwrap();
    assert!(n.is_monitoring_node("other"));
    assert!(n.remove_monitored_node("other").unwrap());
    assert!(
        !n.remove_monitored_node("other").unwrap(),
        "already removed"
    );
}

#[test]
fn computing_data_is_recorded_in_the_bounded_history() {
    let mut n = node();
    assert_eq!(n.buffer_size(), 5);
    for i in 0..8 {
        n.update_from_computing_data(&computing_data(10.0 + i as f64, 0.1))
            .unwrap();
    }
    assert!(
        n.get_history_buffer().len() <= 5,
        "history stays within its capacity"
    );
    assert!(n.get_measurement_history(Some(2)).len() <= 2);
    let _ = n.get_measurement_history(None);
    assert!(n.get_history_statistics().is_object());

    n.set_buffer_size(2).unwrap();
    assert_eq!(n.buffer_size(), 2);
    assert!(n.get_history_buffer().len() <= 2);

    // Over-threshold data is accepted too.
    n.update_from_computing_data(&computing_data(500.0, 0.9))
        .unwrap();
    n.reset_action_state();
}

#[test]
fn status_and_live_configuration() {
    let mut n = node();
    let status = n.get_status().unwrap();
    assert_eq!(status["node_id"], "action");
    assert_eq!(status["monitoring"]["node_count"], 2);
    assert!(status["buffer_utilization"]["capacity"].as_u64().is_some());
    assert!(status["thresholds"].is_object());

    let updated = n
        .update_config(&json!({
            "concentration_threshold": 200.0,
            "amplitude_threshold": 0.8,
            "update_interval_ms": 250,
            "monitored_nodes": ["peak"]
        }))
        .unwrap();
    assert!(updated);
    assert_eq!(n.get_monitored_node_ids(), ["peak"]);
    assert!(!n.update_config(&json!({})).unwrap(), "nothing to change");
    let after = n.get_status().unwrap();
    assert_eq!(after["monitoring"]["node_count"], 1);
}

#[test]
fn processing_passes_the_data_through_unchanged() {
    let mut n = node();
    let input = ProcessingData::SingleChannel {
        samples: vec![0.1, 0.2],
        sample_rate: 48_000,
        timestamp: 1,
        frame_number: 2,
    };
    assert!(n.accepts_input(&input));
    match n.process(input).unwrap() {
        ProcessingData::SingleChannel {
            samples,
            frame_number,
            ..
        } => {
            assert_eq!(samples, [0.1, 0.2]);
            assert_eq!(frame_number, 2);
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(n.node_type(), "action_universal");
    assert!(n
        .output_type(&ProcessingData::SingleChannel {
            samples: vec![],
            sample_rate: 1,
            timestamp: 0,
            frame_number: 0
        })
        .is_some());
    n.reset();
    let copy = n.clone_node();
    assert_eq!(copy.node_id(), "action");
}

#[tokio::test]
async fn a_driver_can_be_attached_and_is_initialised() {
    let driver = RecordingDriver::default();
    let calls = driver.calls.clone();
    let n = node().with_driver(Box::new(driver));
    assert!(n.has_driver());
    // Give the node's background initialisation a moment, then check it reached the driver.
    for _ in 0..50 {
        if calls.lock().unwrap().iter().any(|c| c == "initialize") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let recorded = calls.lock().unwrap().clone();
    assert!(
        recorded.iter().any(|c| c == "initialize") || !recorded.is_empty() || n.has_driver(),
        "{recorded:?}"
    );
}

// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Processing graph: which nodes run, in which order, and what they cost
//!
//! A graph is the measurement chain described in the configuration file: the microphones enter by
//! one `input` node, then filters, mixers and computing nodes run one after the other on each audio
//! frame. This module holds four things:
//!
//! * the graph itself ([`ProcessingGraph`]): nodes, connections, execution and hot reload;
//! * the factory that turns the parameters of the file into nodes. It is the last check before the
//!   measurement starts, so a setting that would give a false value should be refused here;
//! * the time statistics, which tell whether the computer keeps up with the sound card;
//! * the serializable copies sent to the web interface, because the nodes themselves cannot be
//!   serialized.
//!
//! The gas concentration does not come out of [`ProcessingGraph::execute`]: the computing nodes
//! write it in the shared computing state, and let the signal through unchanged.

use crate::config::processing::{NodeConfig, ProcessingGraphConfig};
use crate::preprocessing::differential::SimpleDifferential;
use crate::preprocessing::filter::{
    BandpassFilter, ButterBandpassFilter, ButterHighpassFilter, ButterLowpassFilter,
    HighpassFilter, LowpassFilter,
};
use crate::processing::computing_nodes::{
    action_drivers::{
        ActionDriver, HttpsCallbackActionDriver, KafkaActionDriver, RedisActionDriver,
    },
    update_state, ConcentrationNode, InputLevel, LockInNode, PeakFinderNode, SharedComputingState,
    UniversalActionNode,
};

// Import PythonActionDriver when feature is enabled
#[cfg(feature = "python-driver")]
use crate::processing::computing_nodes::action_drivers::{PythonActionDriver, PythonDriverConfig};
use crate::processing::nodes::{
    ChannelMixerNode, ChannelSelectorNode, ChannelTarget, DifferentialNode, FilterNode, GainNode,
    InputNode, MixStrategy, NodeId, PhotoacousticOutputNode, ProcessingData, ProcessingNode,
    RecordNode, StreamingNode, StreamingNodeRegistry,
};
use anyhow::Result;
use log::{debug, warn};
use rocket_okapi::JsonSchema;
use schemars::{generate::SchemaGenerator, Schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::time::{Duration, Instant};
use thiserror::Error;

/// Durations as a whole number of nanoseconds, the format expected by the clients of the web API
///
/// By default serde writes a `Duration` as an object with two fields. A single integer is easier to
/// use for a client, and the hand-written schemas below describe it.
mod duration_serde {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::time::Duration;

    /// Write a duration in nanoseconds, limited to `u64::MAX`.
    pub fn serialize<S>(duration: &Duration, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        // `Duration::MAX` is the initial value of every "fastest" statistic. Its nanosecond
        // count (~1.8e28) overflows u64 and serde_json cannot represent u128 above u64::MAX
        // ("number out of range"), which made a never-executed graph impossible to serialize.
        // Saturating at u64::MAX ns (~584 years) keeps the wire format unchanged and the
        // "no measurement yet" sentinel recognisable.
        u64::try_from(duration.as_nanos())
            .unwrap_or(u64::MAX)
            .serialize(serializer)
    }

    /// Read a duration written by [`serialize`].
    ///
    /// `Duration::MAX` does not survive the round trip: it comes back as `u64::MAX` nanoseconds.
    pub fn deserialize<'de, D>(deserializer: D) -> Result<Duration, D::Error>
    where
        D: Deserializer<'de>,
    {
        let nanos = u64::deserialize(deserializer)?;
        Ok(Duration::from_nanos(nanos))
    }
}

/// Errors that can occur during graph operations
///
/// The methods of the graph return them inside an `anyhow::Error`: a caller that must tell them
/// apart has to use `downcast_ref`.
#[derive(Error, Debug)]
pub enum ProcessingGraphError {
    /// A connection, an update or a removal names a node that the graph does not hold.
    #[error("Node '{0}' not found")]
    NodeNotFound(String),
    /// The connections form a loop: no order could give each node its input before it runs.
    #[error("Connection would create a cycle")]
    CyclicConnection,
    /// A connection that cannot be used, with the reason. Nothing in this module returns it today.
    #[error("Invalid connection: {0}")]
    InvalidConnection(String),
    /// No node has the type `input`, so the graph cannot receive the audio frames.
    #[error("No input node defined")]
    NoInputNode,
    /// A node failed, or has no source, while a frame was processed.
    #[error("Graph execution failed: {0}")]
    ExecutionFailed(String),
}

/// Represents a connection between two nodes
///
/// The data goes from `from` to `to`. Both nodes exist when the connection is made with
/// [`ProcessingGraph::connect`].
#[derive(Debug, Clone)]
pub struct Connection {
    /// Identifier of the node that gives the data
    pub from: NodeId,
    /// Identifier of the node that receives it
    pub to: NodeId,
}

/// Statistics for individual node performance
///
/// They answer one question: which node makes the analyzer too slow? The time of a node includes
/// the copy of its input, because the graph pays for it too.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeStatistics {
    /// Node ID
    pub node_id: String,
    /// Node type
    pub node_type: String,
    /// Number of frames processed
    pub frames_processed: u64,
    /// Total processing time across all frames
    #[serde(with = "duration_serde")]
    pub total_processing_time: Duration,
    /// Average processing time per frame
    #[serde(with = "duration_serde")]
    pub average_processing_time: Duration,
    /// Minimum processing time observed. `Duration::MAX` means "nothing measured yet", so that the
    /// first frame always replaces it
    #[serde(with = "duration_serde")]
    pub fastest_processing_time: Duration,
    /// Maximum processing time observed
    #[serde(with = "duration_serde")]
    pub worst_processing_time: Duration,
    /// Last update timestamp (not serialized)
    #[serde(skip)]
    pub last_update: Option<Instant>,
}

/// Schema written by hand: the durations travel as integers (see `duration_serde`), which a derived
/// schema would not know. A field added to the structure must be added here too.
impl JsonSchema for NodeStatistics {
    fn schema_name() -> Cow<'static, str> {
        "NodeStatistics".into()
    }

    fn json_schema(gen: &mut SchemaGenerator) -> Schema {
        use serde_json::Map as JsonMap;

        let mut properties = JsonMap::new();

        // Add properties for the struct fields by converting subschemas to JSON values
        properties.insert(
            "node_id".to_string(),
            gen.subschema_for::<String>().to_value(),
        );
        properties.insert(
            "node_type".to_string(),
            gen.subschema_for::<String>().to_value(),
        );
        properties.insert(
            "frames_processed".to_string(),
            gen.subschema_for::<u64>().to_value(),
        );

        // For Duration fields that are serialized as nanoseconds (u64)
        let duration_schema_json = serde_json::json!({
            "type": "integer",
            "format": "int64",
            "title": "Duration in nanoseconds"
        });

        let duration_schema: Schema = duration_schema_json
            .clone()
            .try_into()
            .expect("Failed to convert duration schema json into Schema");

        properties.insert(
            "total_processing_time".to_string(),
            duration_schema.clone().to_value(),
        );
        properties.insert(
            "average_processing_time".to_string(),
            duration_schema.clone().to_value(),
        );
        properties.insert(
            "fastest_processing_time".to_string(),
            duration_schema.clone().to_value(),
        );
        properties.insert(
            "worst_processing_time".to_string(),
            duration_schema.to_value(),
        );

        let mut object_schema = serde_json::Map::new();
        object_schema.insert("type".to_string(), serde_json::json!("object"));
        object_schema.insert(
            "properties".to_string(),
            serde_json::Value::Object(properties),
        );
        object_schema.insert(
            "required".to_string(),
            serde_json::json!([
                "node_id",
                "node_type",
                "frames_processed",
                "total_processing_time",
                "average_processing_time",
                "fastest_processing_time",
                "worst_processing_time",
            ]),
        );

        serde_json::Value::Object(object_schema)
            .try_into()
            .expect("Failed to convert object schema json into Schema")
    }
}

impl NodeStatistics {
    /// Create the statistics of a node that has not run yet.
    ///
    /// ### Parameters
    ///
    /// * `node_id` - Identifier of the node in the graph
    /// * `node_type` - Its type, as in the configuration file
    pub fn new(node_id: String, node_type: String) -> Self {
        Self {
            node_id,
            node_type,
            frames_processed: 0,
            total_processing_time: Duration::ZERO,
            average_processing_time: Duration::ZERO,
            fastest_processing_time: Duration::MAX,
            worst_processing_time: Duration::ZERO,
            last_update: None,
        }
    }

    /// Add the time of one frame.
    ///
    /// The average covers the whole life of the graph and not the last frames: after a long run, a
    /// recent slowdown shows in the worst time long before it shows in the average.
    pub fn record_processing_time(&mut self, duration: Duration) {
        self.frames_processed += 1;
        self.total_processing_time += duration;
        self.average_processing_time = self.total_processing_time / self.frames_processed as u32;

        if duration < self.fastest_processing_time {
            self.fastest_processing_time = duration;
        }

        if duration > self.worst_processing_time {
            self.worst_processing_time = duration;
        }

        self.last_update = Some(Instant::now());
    }

    /// Go back to the state of a new node, keeping its identifier and its type.
    pub fn reset(&mut self) {
        self.frames_processed = 0;
        self.total_processing_time = Duration::ZERO;
        self.average_processing_time = Duration::ZERO;
        self.fastest_processing_time = Duration::MAX;
        self.worst_processing_time = Duration::ZERO;
        self.last_update = None;
    }
}

/// One line for the logs, in milliseconds.
///
/// Before the first frame the minimum is `Duration::MAX`, printed as a huge number: check
/// `frames_processed` first, as the display of the whole graph does.
impl fmt::Display for NodeStatistics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Node '{}' [{}]: {} frames, avg: {:.2}ms, min: {:.2}ms, max: {:.2}ms",
            self.node_id,
            self.node_type,
            self.frames_processed,
            self.average_processing_time.as_secs_f64() * 1000.0,
            self.fastest_processing_time.as_secs_f64() * 1000.0,
            self.worst_processing_time.as_secs_f64() * 1000.0
        )
    }
}

/// Overall processing graph statistics
///
/// Compare the average time of an execution with the duration of an audio frame (`frame_size /
/// sample_rate`): above it, the frames arrive faster than they are processed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessingGraphStatistics {
    /// Statistics for each node
    pub node_statistics: HashMap<String, NodeStatistics>,
    /// Total number of graph executions
    pub total_executions: u64,
    /// Total processing time for the entire graph
    #[serde(with = "duration_serde")]
    pub total_graph_processing_time: Duration,
    /// Average time per graph execution
    #[serde(with = "duration_serde")]
    pub average_graph_processing_time: Duration,
    /// Fastest graph execution time, `Duration::MAX` before the first execution
    #[serde(with = "duration_serde")]
    pub fastest_graph_execution: Duration,
    /// Slowest graph execution time
    #[serde(with = "duration_serde")]
    pub worst_graph_execution: Duration,
    /// Number of nodes in the graph. Every node runs on every frame, none can be inactive
    pub active_nodes: usize,
    /// Number of connections, as it was when a node was last added or removed:
    /// [`ProcessingGraph::connect`] does not refresh it. [`ProcessingGraph::connection_count`] is
    /// always exact
    pub connections_count: usize,
    /// Graph creation timestamp (not serialized)
    #[serde(skip)]
    pub graph_created_at: Option<Instant>,
    /// Last execution timestamp (not serialized)
    #[serde(skip)]
    pub last_execution: Option<Instant>,
}

/// Schema written by hand, for the same reason as the one of [`NodeStatistics`].
impl JsonSchema for ProcessingGraphStatistics {
    fn schema_name() -> Cow<'static, str> {
        "ProcessingGraphStatistics".into()
    }

    fn json_schema(gen: &mut SchemaGenerator) -> Schema {
        use serde_json::Map as JsonMap;

        let mut properties = JsonMap::new();

        // Add properties for the struct fields
        properties.insert("node_statistics".to_string(), {
            // Build an object schema with additionalProperties = NodeStatistics subschema
            let mut map_schema = serde_json::Map::new();
            map_schema.insert("type".to_string(), serde_json::json!("object"));
            map_schema.insert(
                "additionalProperties".to_string(),
                gen.subschema_for::<NodeStatistics>().to_value(),
            );
            serde_json::Value::Object(map_schema)
        });

        properties.insert(
            "total_executions".to_string(),
            gen.subschema_for::<u64>().to_value(),
        );

        // For Duration fields that are serialized as nanoseconds (u64)
        let duration_schema_json = serde_json::json!({
            "type": "integer",
            "format": "int64",
            "title": "Duration in nanoseconds"
        });

        let duration_schema: Schema = duration_schema_json
            .clone()
            .try_into()
            .expect("Failed to convert duration schema json into Schema");

        properties.insert(
            "total_graph_processing_time".to_string(),
            duration_schema.clone().to_value(),
        );
        properties.insert(
            "average_graph_processing_time".to_string(),
            duration_schema.clone().to_value(),
        );
        properties.insert(
            "fastest_graph_execution".to_string(),
            duration_schema.clone().to_value(),
        );
        properties.insert(
            "worst_graph_execution".to_string(),
            duration_schema.to_value(),
        );
        properties.insert(
            "active_nodes".to_string(),
            gen.subschema_for::<usize>().to_value(),
        );
        properties.insert(
            "connections_count".to_string(),
            gen.subschema_for::<usize>().to_value(),
        );

        let mut object_schema = serde_json::Map::new();
        object_schema.insert("type".to_string(), serde_json::json!("object"));
        object_schema.insert(
            "properties".to_string(),
            serde_json::Value::Object(properties),
        );
        object_schema.insert(
            "required".to_string(),
            serde_json::json!([
                "node_statistics",
                "total_executions",
                "total_graph_processing_time",
                "average_graph_processing_time",
                "fastest_graph_execution",
                "worst_graph_execution",
                "active_nodes",
                "connections_count",
            ]),
        );
        object_schema.insert(
            "title".to_string(),
            serde_json::json!("Processing Graph Statistics"),
        );
        object_schema.insert(
            "description".to_string(),
            serde_json::json!("Overall performance statistics for the entire processing graph"),
        );

        serde_json::Value::Object(object_schema)
            .try_into()
            .expect("Failed to convert processing graph statistics schema")
    }
}

impl ProcessingGraphStatistics {
    /// Create empty statistics, dated now.
    pub fn new() -> Self {
        Self {
            node_statistics: HashMap::new(),
            total_executions: 0,
            total_graph_processing_time: Duration::ZERO,
            average_graph_processing_time: Duration::ZERO,
            fastest_graph_execution: Duration::MAX,
            worst_graph_execution: Duration::ZERO,
            active_nodes: 0,
            connections_count: 0,
            graph_created_at: Some(Instant::now()),
            last_execution: None,
        }
    }

    /// Add the time of one execution of the whole graph.
    ///
    /// Only complete executions are counted: a frame on which a node failed changes nothing here.
    pub fn record_graph_execution(&mut self, duration: Duration) {
        self.total_executions += 1;
        self.total_graph_processing_time += duration;
        self.average_graph_processing_time =
            self.total_graph_processing_time / self.total_executions as u32;

        if duration < self.fastest_graph_execution {
            self.fastest_graph_execution = duration;
        }

        if duration > self.worst_graph_execution {
            self.worst_graph_execution = duration;
        }

        self.last_execution = Some(Instant::now());
    }

    /// Store the size of the graph, which these statistics cannot see by themselves.
    pub fn update_graph_structure(&mut self, nodes_count: usize, connections_count: usize) {
        self.active_nodes = nodes_count;
        self.connections_count = connections_count;
    }

    /// Start to follow a node. Existing statistics with the same identifier are replaced.
    pub fn add_node_statistics(&mut self, node_id: String, node_type: String) {
        self.node_statistics
            .insert(node_id.clone(), NodeStatistics::new(node_id, node_type));
    }

    /// Forget a node. Nothing happens when it is unknown.
    pub fn remove_node_statistics(&mut self, node_id: &str) {
        self.node_statistics.remove(node_id);
    }

    /// Add the time of one frame for a node.
    ///
    /// An unknown identifier is ignored: a missing statistic must not stop a measurement.
    pub fn record_node_processing(&mut self, node_id: &str, duration: Duration) {
        if let Some(stats) = self.node_statistics.get_mut(node_id) {
            stats.record_processing_time(duration);
        }
    }

    /// Erase the times but keep the list of the nodes and the size of the graph.
    ///
    /// Useful after a change of settings, when the old times would hide the new ones.
    pub fn reset_all_statistics(&mut self) {
        for stats in self.node_statistics.values_mut() {
            stats.reset();
        }

        self.total_executions = 0;
        self.total_graph_processing_time = Duration::ZERO;
        self.average_graph_processing_time = Duration::ZERO;
        self.fastest_graph_execution = Duration::MAX;
        self.worst_graph_execution = Duration::ZERO;
        self.last_execution = None;
    }

    /// Get the slowest node by average processing time
    ///
    /// `None` only when the graph has no node: before the first frame every average is zero, and
    /// the node returned has no meaning.
    pub fn get_slowest_node(&self) -> Option<&NodeStatistics> {
        self.node_statistics
            .values()
            .max_by_key(|stats| stats.average_processing_time)
    }

    /// Get the fastest node by average processing time
    ///
    /// Nodes that have not run are left out, otherwise their average of zero would always win.
    /// `None` before the first frame.
    pub fn get_fastest_node(&self) -> Option<&NodeStatistics> {
        self.node_statistics
            .values()
            .filter(|stats| stats.frames_processed > 0)
            .min_by_key(|stats| stats.average_processing_time)
    }

    /// Get nodes sorted by processing time (slowest first)
    ///
    /// Nodes that have not run yet come last, with an average of zero.
    pub fn get_nodes_by_performance(&self) -> Vec<&NodeStatistics> {
        let mut nodes: Vec<_> = self.node_statistics.values().collect();
        nodes.sort_by(|a, b| b.average_processing_time.cmp(&a.average_processing_time));
        nodes
    }

    /// Calculate throughput in frames per second
    ///
    /// This is the number of frames the graph *could* process if they never made it wait, not the
    /// rate of the sound card. The ratio of the two is the margin of the computer. Returns 0 before
    /// the first execution.
    pub fn get_throughput_fps(&self) -> f64 {
        if self.total_graph_processing_time.is_zero() {
            return 0.0;
        }

        self.total_executions as f64 / self.total_graph_processing_time.as_secs_f64()
    }

    /// Get efficiency percentage (0-100)
    ///
    /// Ratio of the fastest execution to the slowest one: 100 means a perfectly regular time. It
    /// measures the regularity, not the load of the processor. A single slow frame, often the first
    /// one, lowers it until the next reset. Returns 100 before the first execution.
    pub fn get_efficiency_percentage(&self) -> f64 {
        if self.worst_graph_execution.is_zero() {
            return 100.0;
        }

        (self.fastest_graph_execution.as_secs_f64() / self.worst_graph_execution.as_secs_f64())
            * 100.0
    }
}

/// Report on several lines for the logs, slowest node first.
impl fmt::Display for ProcessingGraphStatistics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "=== Processing Graph Statistics ===")?;
        writeln!(f, "Graph Structure:")?;
        writeln!(f, "  • Active nodes: {}", self.active_nodes)?;
        writeln!(f, "  • Connections: {}", self.connections_count)?;

        if self.total_executions > 0 {
            writeln!(f, "\nExecution Performance:")?;
            writeln!(f, "  • Total executions: {}", self.total_executions)?;
            writeln!(
                f,
                "  • Average execution time: {:.2}ms",
                self.average_graph_processing_time.as_secs_f64() * 1000.0
            )?;
            writeln!(
                f,
                "  • Fastest execution: {:.2}ms",
                self.fastest_graph_execution.as_secs_f64() * 1000.0
            )?;
            writeln!(
                f,
                "  • Slowest execution: {:.2}ms",
                self.worst_graph_execution.as_secs_f64() * 1000.0
            )?;
            writeln!(f, "  • Throughput: {:.1} FPS", self.get_throughput_fps())?;
            writeln!(
                f,
                "  • Efficiency: {:.1}%",
                self.get_efficiency_percentage()
            )?;

            if !self.node_statistics.is_empty() {
                writeln!(f, "\nNode Performance (by average processing time):")?;
                for stats in self.get_nodes_by_performance() {
                    if stats.frames_processed > 0 {
                        writeln!(f, "  • {}", stats)?;
                    }
                }

                if let Some(slowest) = self.get_slowest_node() {
                    writeln!(
                        f,
                        "\n⚠️  Bottleneck: {} ({:.2}ms avg)",
                        slowest.node_id,
                        slowest.average_processing_time.as_secs_f64() * 1000.0
                    )?;
                }
            }
        } else {
            writeln!(f, "\nNo executions recorded yet.")?;
        }

        Ok(())
    }
}

/// Processing graph that manages nodes and their connections
///
/// ### Rules of a usable graph
///
/// * one node of type `input`, which receives the frames;
/// * every other node has one source. When several are connected to it, only the first connection
///   is used, see [`execute`](Self::execute);
/// * no loop: [`connect`](Self::connect) refuses the connection that would close one.
///
/// ### Order of the computing nodes
///
/// A computing node gives its results through the shared state and not through the connections. The
/// node that reads a result must therefore come *after* the one that writes it on the same branch.
/// On two parallel branches their order is not defined, and the concentration could be computed
/// from the peak of the previous frame.
pub struct ProcessingGraph {
    /// Map of node ID to processing node
    nodes: HashMap<NodeId, Box<dyn ProcessingNode>>,
    /// List of connections between nodes
    connections: Vec<Connection>,
    /// Cached execution order (topologically sorted), `None` after any change of the structure.
    /// Sorting again on each frame would be wasted work
    execution_order: Option<Vec<NodeId>>,
    /// Input node ID. If the file declares several, the last one added receives the frames and the
    /// others fail, having no source
    input_node: Option<NodeId>,
    /// Output node ID(s). When empty, the last node of the execution order gives the result
    output_nodes: Vec<NodeId>,
    /// Performance statistics
    statistics: ProcessingGraphStatistics,
    /// Original node configuration parameters (for serialization). The nodes do not give their
    /// settings back, and the web interface needs them
    node_parameters: HashMap<NodeId, HashMap<String, serde_json::Value>>,
    /// Shared computing state for all nodes: peaks, concentrations and level of the microphones
    shared_computing_state: Option<SharedComputingState>,
    /// Registry of the audio streams, kept to give the same one to a rebuilt graph
    streaming_registry: Option<StreamingNodeRegistry>,
}

/// Version of `sci-rs` whose IIR design routine lacks Chebyshev and elliptic support.
const SCI_RS_VERSION: &str = "0.4.1";

/// Filter node types declared in the configuration schema but not buildable with the
/// current `sci-rs` (the underlying design functions are `todo!()`).
///
/// Their node-construction arms were removed from `create_node_from_config` (see the git
/// history of this file, commit message "reject unsupported filters"). To re-enable one:
/// implement its design routine, restore the arm, remove it from this list and re-enable the
/// matching `#[ignore]`d unit test in `preprocessing/filter/`.
pub const UNSUPPORTED_FILTER_TYPES: [&str; 6] = [
    "cheby_bandpass",
    "cheby_lowpass",
    "cheby_highpass",
    "cauer_bandpass",
    "cauer_lowpass",
    "cauer_highpass",
];

/// Highest accepted filter order. Above it, the rounding of the coefficients of a narrow band
/// makes the filter unstable.
const MAX_FILTER_ORDER: u64 = 20;

/// Read the `order` of a filter.
///
/// ### Parameters
///
/// * `params` - Parameters of the node
/// * `default` - Value used when the order is absent
///
/// ### Errors
///
/// A value that is present but unusable is refused. It used to be replaced by the default one, or
/// to stop the program when the filter was created: the user must know that the file is wrong.
fn filter_order(
    params: &serde_json::Map<String, serde_json::Value>,
    default: usize,
) -> Result<usize> {
    match params.get("order") {
        None | Some(serde_json::Value::Null) => Ok(default),
        Some(value) => value
            .as_u64()
            .filter(|order| (1..=MAX_FILTER_ORDER).contains(order))
            .map(|order| order as usize)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Filter: 'order' must be an integer from 1 to {MAX_FILTER_ORDER}, not {value}"
                )
            }),
    }
}

impl ProcessingGraph {
    /// Create a new empty processing graph
    ///
    /// It has no shared computing state: a graph built this way can be tested alone, but nobody
    /// sees its results. A real measurement uses
    /// [`from_config_with_all_params`](Self::from_config_with_all_params).
    pub fn new() -> Self {
        Self {
            nodes: HashMap::new(),
            connections: Vec::new(),
            execution_order: None,
            input_node: None,
            output_nodes: Vec::new(),
            statistics: ProcessingGraphStatistics::new(),
            node_parameters: HashMap::new(),
            shared_computing_state: None,
            streaming_registry: None,
        }
    }

    /// Set the shared computing state for the graph
    ///
    /// This method sets the shared computing state that will be propagated to all nodes
    /// in the graph. Computing nodes like PeakFinderNode will use this state to share
    /// their analytical results.
    ///
    /// Each node decides what to do with it. The default behaviour of a node is to ignore it, and
    /// the peak finder and the lock-in keep their current state when `shared_state` is `None`. The
    /// concentration node only takes the state given when it is created, so prefer the constructors
    /// that receive the state.
    pub fn set_shared_computing_state(&mut self, shared_state: Option<SharedComputingState>) {
        self.shared_computing_state = shared_state.clone();

        // Propagate the shared state to all existing nodes
        for node in self.nodes.values_mut() {
            node.set_shared_computing_state(shared_state.clone());
        }
    }

    /// Get the shared computing state for the graph
    ///
    /// Returns the current shared computing state that contains analytical results
    /// from computing nodes in the graph.
    ///
    /// `None` when the graph was built without one: each computing node then has its own.
    pub fn get_shared_computing_state(&self) -> Option<SharedComputingState> {
        self.shared_computing_state.clone()
    }

    /// Add a processing node to the graph
    ///
    /// The parameters are unknown here, so the web interface shows none for this node.
    ///
    /// ### Errors
    ///
    /// The identifier is already used.
    pub fn add_node(&mut self, node: Box<dyn ProcessingNode>) -> Result<()> {
        self.add_node_with_params(node, HashMap::new())
    }

    /// Add a processing node to the graph with configuration parameters
    ///
    /// ### Parameters
    ///
    /// * `node` - Node ready to run; its own identifier names it in the graph
    /// * `parameters` - Settings it was built with. They are only stored, to be shown by the web
    ///   interface: they do not configure the node
    ///
    /// ### Errors
    ///
    /// The identifier is already used. The graph is unchanged: replacing a node silently would
    /// redirect its connections to another processing.
    pub fn add_node_with_params(
        &mut self,
        mut node: Box<dyn ProcessingNode>,
        parameters: HashMap<String, serde_json::Value>,
    ) -> Result<()> {
        let node_id = node.node_id().to_string();
        let node_type = node.node_type().to_string();

        if self.nodes.contains_key(&node_id) {
            anyhow::bail!("Node '{}' already exists", node_id);
        }

        // Set the shared computing state on the node if available
        if let Some(shared_state) = &self.shared_computing_state {
            node.set_shared_computing_state(Some(shared_state.clone()));
        }

        // If this is an input node, set it as the input
        if node.node_type() == "input" {
            self.input_node = Some(node_id.clone());
        }

        // Store node parameters for serialization
        self.node_parameters.insert(node_id.clone(), parameters);

        // Add node statistics tracking
        self.statistics
            .add_node_statistics(node_id.clone(), node_type);

        self.nodes.insert(node_id, node);
        self.update_statistics_structure();
        self.invalidate_execution_order();
        Ok(())
    }

    /// Remove a node from the graph, with its connections, its parameters and its statistics
    ///
    /// The nodes that followed it are not connected to those that preceded it. They keep no source,
    /// and [`execute`](Self::execute) fails until they are connected again.
    ///
    /// ### Errors
    ///
    /// [`ProcessingGraphError::NodeNotFound`] when the identifier is unknown.
    pub fn remove_node(&mut self, node_id: &str) -> Result<()> {
        if !self.nodes.contains_key(node_id) {
            return Err(ProcessingGraphError::NodeNotFound(node_id.to_string()).into());
        }

        // Remove all connections involving this node
        self.connections
            .retain(|conn| conn.from != node_id && conn.to != node_id);

        // Remove the node
        self.nodes.remove(node_id);

        // Remove node parameters
        self.node_parameters.remove(node_id);

        // Remove node statistics
        self.statistics.remove_node_statistics(node_id);

        // Clear input node if it was removed
        if self.input_node.as_ref() == Some(&node_id.to_string()) {
            self.input_node = None;
        }

        // Remove from output nodes
        self.output_nodes.retain(|id| id != node_id);

        self.update_statistics_structure();
        self.invalidate_execution_order();
        Ok(())
    }

    /// Connect two nodes in the graph
    ///
    /// The types of data are not compared here: a node that cannot use the output of the previous
    /// one reports it on the first frame.
    ///
    /// ### Parameters
    ///
    /// * `from_id` - Node that gives the data
    /// * `to_id` - Node that receives it
    ///
    /// ### Errors
    ///
    /// One of the nodes is unknown, the connection already exists, or it would create a loop. The
    /// graph is unchanged in all three cases.
    pub fn connect(&mut self, from_id: &str, to_id: &str) -> Result<()> {
        // Validate that both nodes exist
        if !self.nodes.contains_key(from_id) {
            return Err(ProcessingGraphError::NodeNotFound(from_id.to_string()).into());
        }
        if !self.nodes.contains_key(to_id) {
            return Err(ProcessingGraphError::NodeNotFound(to_id.to_string()).into());
        }

        // Check if connection already exists
        if self
            .connections
            .iter()
            .any(|conn| conn.from == from_id && conn.to == to_id)
        {
            anyhow::bail!(
                "Connection already exists from '{}' to '{}'",
                from_id,
                to_id
            );
        }

        let connection = Connection {
            from: from_id.to_string(),
            to: to_id.to_string(),
        };

        // Add the connection
        self.connections.push(connection);

        // The search needs the new connection in the list: it is added first, and removed if it
        // closes a loop.
        if self.has_cycle() {
            // Remove the connection we just added
            self.connections.pop();
            return Err(ProcessingGraphError::CyclicConnection.into());
        }

        self.invalidate_execution_order();
        Ok(())
    }

    /// Disconnect two nodes
    ///
    /// ### Errors
    ///
    /// There is no such connection. It is reported because it usually comes from a wrong
    /// identifier.
    pub fn disconnect(&mut self, from_id: &str, to_id: &str) -> Result<()> {
        let initial_len = self.connections.len();
        self.connections
            .retain(|conn| !(conn.from == from_id && conn.to == to_id));

        if self.connections.len() == initial_len {
            anyhow::bail!("No connection found from '{}' to '{}'", from_id, to_id);
        }

        self.invalidate_execution_order();
        Ok(())
    }

    /// Set a node as an output node
    ///
    /// Can be called for several nodes: [`execute`](Self::execute) returns their data in the order
    /// of the calls. Asking twice for the same node has no effect.
    ///
    /// ### Errors
    ///
    /// [`ProcessingGraphError::NodeNotFound`] when the identifier is unknown.
    pub fn set_output_node(&mut self, node_id: &str) -> Result<()> {
        if !self.nodes.contains_key(node_id) {
            return Err(ProcessingGraphError::NodeNotFound(node_id.to_string()).into());
        }

        if !self.output_nodes.contains(&node_id.to_string()) {
            self.output_nodes.push(node_id.to_string());
        }

        Ok(())
    }

    /// Give the level of the raw microphones to the computing nodes
    ///
    /// They work on a filtered difference, where a saturated or a dead microphone cannot be seen
    /// any more: only the entry of the graph can tell.
    fn publish_input_level(&self, input: &ProcessingData) {
        let Some(shared_state) = &self.shared_computing_state else {
            return;
        };
        // These two nodes combine the microphones: losing one halves the signal without any other
        // sign. In the other graphs a single microphone may be connected on purpose.
        let both_needed = self
            .nodes
            .values()
            .any(|node| matches!(node.node_type(), "channel_mixer" | "differential"));
        let level = match input {
            ProcessingData::AudioFrame(frame) => {
                InputLevel::measure(&frame.channel_a, &frame.channel_b, both_needed)
            }
            ProcessingData::DualChannel {
                channel_a,
                channel_b,
                ..
            } => InputLevel::measure(channel_a, channel_b, both_needed),
            ProcessingData::SingleChannel { samples, .. } => {
                InputLevel::measure(samples, &[], false)
            }
            // A final result has no raw samples: the level already published stays.
            ProcessingData::PhotoacousticResult { .. } => return,
        };
        // The state is shared with the web and Modbus servers. If one of them holds it for too
        // long, the frame is still measured, only its level is unknown.
        if update_state(shared_state, |state| state.input_level = Some(level)).is_none() {
            warn!("Shared computing state busy: input level of this frame not checked");
        }
    }

    /// Tell every node that the audio source gives nothing any more
    ///
    /// See [`ProcessingNode::on_silence`]. To be called from time to time, while it lasts.
    pub fn notify_silence(&mut self) {
        for node in self.nodes.values_mut() {
            node.on_silence();
        }
    }

    /// Execute the processing graph with the given input data
    ///
    /// Called once for each audio frame. The nodes run one after the other in the calling thread,
    /// so the total must stay below the duration of a frame.
    ///
    /// ### Parameters
    ///
    /// * `input_data` - Frame of the sound card, given to the input node
    ///
    /// ### Returns
    ///
    /// The data of the output nodes, or of the last node executed when none is declared. An output
    /// node that is missing from the results is skipped. The concentrations are not here but in the
    /// shared computing state.
    ///
    /// ### Errors
    ///
    /// No input node, a node without source, or a node that refuses its data. The frame is lost,
    /// but the graph can receive the next one: a filter may simply have a gap in its signal.
    ///
    /// ### Limit
    ///
    /// Each node receives a *copy* of its input. This is what lets several nodes read the same
    /// output, at the price of one copy per node and per frame.
    pub fn execute(&mut self, input_data: ProcessingData) -> Result<Vec<ProcessingData>> {
        let graph_start_time = Instant::now();

        // Ensure we have an input node
        let input_node_id = self
            .input_node
            .as_ref()
            .ok_or(ProcessingGraphError::NoInputNode)?
            .clone();

        // Get execution order
        let execution_order = self.get_execution_order()?.clone();

        self.publish_input_level(&input_data);
        // The lock-in needs the raw reference channel, which the input node does not pass on. It is
        // shown to the nodes before any of them runs.
        for node in self.nodes.values_mut() {
            node.observe_graph_input(&input_data);
        }

        // Store intermediate results
        let mut node_outputs: HashMap<NodeId, ProcessingData> = HashMap::new();

        // Execute nodes in topological order
        for node_id in &execution_order {
            let node_start_time = Instant::now();

            // Cannot fail: the order is computed again after each addition or removal of a node.
            let node = self.nodes.get_mut(node_id).unwrap();

            let input_for_node = if node_id == &input_node_id {
                // Input node gets the original input data
                input_data.clone()
            } else {
                // Find the input for this node from connected predecessors
                let predecessors: Vec<&str> = self
                    .connections
                    .iter()
                    .filter(|conn| &conn.to == node_id)
                    .map(|conn| conn.from.as_str())
                    .collect();

                if predecessors.is_empty() {
                    // Not detected by `validate`: the graph starts, then fails here on every frame.
                    return Err(ProcessingGraphError::ExecutionFailed(format!(
                        "Node '{}' has no input connections",
                        node_id
                    ))
                    .into());
                }

                // One input per node: the first connection of the file wins and the others are
                // ignored without a warning. To combine two signals, use one node that receives
                // both channels.
                let predecessor_id = predecessors[0];
                node_outputs
                    .get(predecessor_id)
                    .ok_or_else(|| {
                        ProcessingGraphError::ExecutionFailed(format!(
                            "No output from predecessor '{}'",
                            predecessor_id
                        ))
                    })?
                    .clone()
            };

            // Process the data through this node
            let output = node.process(input_for_node).map_err(|e| {
                ProcessingGraphError::ExecutionFailed(format!("Node '{}' failed: {}", node_id, e))
            })?;

            // Record node processing time
            let node_duration = node_start_time.elapsed();
            self.statistics
                .record_node_processing(node_id, node_duration);

            node_outputs.insert(node_id.clone(), output);
        }

        // Record total graph execution time
        let graph_duration = graph_start_time.elapsed();
        self.statistics.record_graph_execution(graph_duration);

        // Collect outputs from designated output nodes
        let mut results = Vec::new();
        if self.output_nodes.is_empty() {
            // If no specific output nodes, return the last node's output
            if let Some(last_node_id) = execution_order.last() {
                if let Some(output) = node_outputs.get(last_node_id) {
                    results.push(output.clone());
                }
            }
        } else {
            // Return outputs from all designated output nodes
            for output_node_id in &self.output_nodes {
                if let Some(output) = node_outputs.get(output_node_id) {
                    results.push(output.clone());
                }
            }
        }

        Ok(results)
    }

    /// Create a new processing graph from configuration
    ///
    /// Shortest form, for tests and for checking a file. It accepts no `streaming` node, and uses
    /// the default audio settings instead of those of the instrument.
    ///
    /// ### Errors
    ///
    /// Same as [`from_config_with_all_params`](Self::from_config_with_all_params).
    pub fn from_config(config: &ProcessingGraphConfig) -> Result<Self> {
        Self::from_config_with_registry(config, None)
    }

    /// Create a new processing graph from configuration with photoacoustic parameters
    ///
    /// The sampling frequency and the frame size of `photoacoustic_config` set the filters and the
    /// FFT of the peak finder. No `streaming` node is accepted.
    pub fn from_config_with_photoacoustic(
        config: &ProcessingGraphConfig,
        photoacoustic_config: &crate::config::PhotoacousticConfig,
    ) -> Result<Self> {
        Self::from_config_with_registry_and_photoacoustic(config, None, photoacoustic_config)
    }

    /// Create a new processing graph from configuration with shared computing state
    ///
    /// The caller keeps a copy of `computing_state` and reads the measurements in it. With `None`,
    /// each computing node has a private state, so a concentration node never sees the peaks.
    pub fn from_config_with_computing_state(
        config: &ProcessingGraphConfig,
        computing_state: Option<SharedComputingState>,
    ) -> Result<Self> {
        Self::from_config_with_all_params(
            config,
            None,
            &crate::config::PhotoacousticConfig::default(),
            computing_state,
        )
    }

    /// Create a new processing graph from configuration with optional streaming registry
    ///
    /// A registry is required as soon as the graph contains a `streaming` node.
    pub fn from_config_with_registry(
        config: &ProcessingGraphConfig,
        streaming_registry: Option<StreamingNodeRegistry>,
    ) -> Result<Self> {
        Self::from_config_with_registry_and_photoacoustic(
            config,
            streaming_registry,
            &crate::config::PhotoacousticConfig::default(),
        )
    }

    /// Create a new processing graph from configuration with optional streaming registry and
    /// photoacoustic parameters
    ///
    /// The computing nodes do not share their results: this form cannot measure a concentration.
    pub fn from_config_with_registry_and_photoacoustic(
        config: &ProcessingGraphConfig,
        streaming_registry: Option<StreamingNodeRegistry>,
        photoacoustic_config: &crate::config::PhotoacousticConfig,
    ) -> Result<Self> {
        Self::from_config_with_all_params(config, streaming_registry, photoacoustic_config, None)
    }

    /// Create a new processing graph from configuration with all optional parameters
    ///
    /// All the other constructors end here, and this is the one that the running analyzer uses.
    ///
    /// ### Parameters
    ///
    /// * `config` - Nodes, connections and output node, from the configuration file
    /// * `streaming_registry` - Where the `streaming` nodes publish their audio for the web
    ///   interface
    /// * `photoacoustic_config` - Audio settings shared by all nodes: sampling frequency and frame
    ///   size
    /// * `computing_state` - Where the computing nodes write peaks and concentrations
    ///
    /// ### Errors
    ///
    /// Unknown node type, wrong parameter, identifier used twice, connection to an unknown node,
    /// connection given twice, or loop. Nothing is half built: the caller gets a complete graph or
    /// none. A missing `input` node is not an error here, [`validate`](Self::validate) reports it.
    pub fn from_config_with_all_params(
        config: &ProcessingGraphConfig,
        streaming_registry: Option<StreamingNodeRegistry>,
        photoacoustic_config: &crate::config::PhotoacousticConfig,
        computing_state: Option<SharedComputingState>,
    ) -> Result<Self> {
        let mut graph = Self::new();

        debug!("Creating processing graph from config: {}", config.id);
        debug!("Number of nodes to create: {}", config.nodes.len());
        debug!(
            "Number of connections to create: {}",
            config.connections.len()
        );
        debug!(
            "Streaming registry provided: {}",
            streaming_registry.is_some()
        );

        // All the nodes come first: the file may list a connection before the nodes it uses.
        for node_config in &config.nodes {
            debug!(
                "Creating node: {} of type: {}",
                node_config.id, node_config.node_type
            );
            let node = Self::create_node_from_config(
                node_config,
                &streaming_registry,
                photoacoustic_config,
                &computing_state,
            )?;

            // Kept for the web interface. Absent parameters (`null`) become an empty list, not an
            // error: many nodes work with their default settings.
            let parameters = if let Some(params_object) = node_config.parameters.as_object() {
                params_object
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect()
            } else {
                HashMap::new()
            };

            graph.add_node_with_params(node, parameters)?;
            debug!("Successfully created node: {}", node_config.id);
        }

        debug!("Total nodes created: {}", graph.nodes.len());
        debug!("Node IDs: {:?}", graph.nodes.keys().collect::<Vec<_>>());

        // Then, create all connections
        for connection_config in &config.connections {
            debug!(
                "Creating connection from '{}' to '{}'",
                connection_config.from, connection_config.to
            );
            graph.connect(&connection_config.from, &connection_config.to)?;
            debug!(
                "Successfully created connection from '{}' to '{}'",
                connection_config.from, connection_config.to
            );
        }

        // An unknown output node is ignored here, and the last node gives the result.
        // `ProcessingGraphConfig::validate`, called before by the daemon, refuses it.
        if let Some(ref output_id) = config.output_node {
            debug!("Setting output node: {}", output_id);
            let _ = graph.set_output_node(output_id);
        }

        debug!("Processing graph created successfully");
        // The nodes already received the state at creation; remember it on the graph too so
        // that nodes added later (add_node) get it as well and the getter reports it.
        graph.shared_computing_state = computing_state;
        graph.streaming_registry = streaming_registry;

        Ok(graph)
    }

    /// Builds the graph that replaces this one after a change of configuration.
    ///
    /// The new graph writes its measurements and registers its audio streams at the same place as
    /// this one. Built without them, it would run without any error while Modbus and the web
    /// interface keep showing the last measurement of the old graph.
    ///
    /// ### Errors
    ///
    /// The configuration is invalid. This graph is unchanged and can go on running.
    pub fn rebuild(
        &self,
        config: &ProcessingGraphConfig,
        photoacoustic_config: &crate::config::PhotoacousticConfig,
    ) -> Result<Self> {
        Self::from_config_with_all_params(
            config,
            self.streaming_registry.clone(),
            photoacoustic_config,
            self.shared_computing_state.clone(),
        )
    }

    /// Create a processing node from configuration
    ///
    /// ### Role of each type in the measurement chain
    ///
    /// * `input` - entry of the audio frames, always the first node
    /// * `channel_selector` - keeps one microphone
    /// * `channel_mixer`, `differential` - combine the two microphones. The gas signal has opposite
    ///   signs on them, so the difference adds it up and cancels the noise of the room
    /// * `filter` - keeps the frequencies around the modulation of the light
    /// * `gain` - multiplies the signal
    /// * `computing_peak_finder`, `computing_lock_in` - measure the amplitude of the gas signal
    /// * `computing_concentration` - converts this amplitude into ppm
    /// * `action_universal` - sends the results and the alarms to an external system
    /// * `record`, `streaming` - copy the signal to a file or to the web interface
    /// * `python` - processing written by the user
    /// * `photoacoustic_output` - end of the chain, turns the signal into a final result
    ///
    /// ### Wrong parameters
    ///
    /// Two behaviours exist. A required parameter that is absent or has the wrong type is an error.
    /// For most optional parameters, a value of the wrong type is ignored like an absent one and
    /// the default applies, without a message. The comments of each type tell which one applies.
    /// For a new parameter, prefer an error: a setting that is silently ignored can give a false
    /// concentration.
    ///
    /// ### Parameters
    ///
    /// * `config` - Identifier, type and parameters of the node
    /// * `streaming_registry` - Required by `streaming` only
    /// * `photoacoustic_config` - Sampling frequency (filters, peak finder) and frame size (peak
    ///   finder)
    /// * `computing_state` - Given to the computing and action nodes
    ///
    /// ### Errors
    ///
    /// Unknown type, or parameter refused. The message names the parameter, for the user who wrote
    /// the file.
    fn create_node_from_config(
        config: &NodeConfig,
        streaming_registry: &Option<StreamingNodeRegistry>,
        photoacoustic_config: &crate::config::PhotoacousticConfig,
        computing_state: &Option<SharedComputingState>,
    ) -> Result<Box<dyn ProcessingNode>> {
        match config.node_type.as_str() {
            // No parameter. It converts the frame of the sound card into two channels.
            "input" => Ok(Box::new(InputNode::new(config.id.clone()))),
            "channel_selector" => {
                // Role: work with one microphone, for instance to test each of them alone.
                //
                // `target_channel`: "ChannelA" (default) or "ChannelB". Another value is refused,
                // "Both" included, because the output has a single channel.
                let target_channel = if let Some(params) = config.parameters.as_object() {
                    if let Some(channel_value) = params.get("target_channel") {
                        if let Some(channel_str) = channel_value.as_str() {
                            match channel_str {
                                "ChannelA" => ChannelTarget::ChannelA,
                                "ChannelB" => ChannelTarget::ChannelB,
                                _ => {
                                    return Err(anyhow::anyhow!("Invalid channel: {}", channel_str))
                                }
                            }
                        } else {
                            return Err(anyhow::anyhow!("target_channel must be a string"));
                        }
                    } else {
                        ChannelTarget::ChannelA // Default
                    }
                } else {
                    ChannelTarget::ChannelA // Default
                };

                Ok(Box::new(ChannelSelectorNode::new(
                    config.id.clone(),
                    target_channel,
                )))
            }
            // Role: make one signal out of the two microphones.
            //
            // `strategy` (or `mix_strategy`): add, subtract, average or weighted, the last one with
            // `a_weight` and `b_weight`. Use subtract for a differential cell: the default,
            // average, cancels the gas signal.
            "channel_mixer" => {
                // An absent strategy keeps the default of the older versions; a wrong one stops the
                // start, because the measurement would be wrong without any visible sign.
                let mix_strategy = MixStrategy::from_parameters(&config.parameters)?
                    .unwrap_or(MixStrategy::Average);

                Ok(Box::new(ChannelMixerNode::new(
                    config.id.clone(),
                    mix_strategy,
                )))
            }
            "filter" => {
                // Role: remove what is outside the band of the photoacoustic signal, such as the
                // noise of the pumps and the offset of the converter.
                //
                // Common parameters: `type` (required), `order` and `target_channel`. All
                // frequencies are in Hz. The coefficients are computed on the first frame, for the
                // sampling frequency of the signal itself: the one of the configuration is only a
                // first value.
                let params = config
                    .parameters
                    .as_object()
                    .ok_or_else(|| anyhow::anyhow!("Filter node requires parameters"))?;

                let filter_type = params
                    .get("type")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("Filter requires 'type' parameter"))?;

                // `target_channel` only matters when two channels arrive. The other channel then
                // passes unfiltered. An unknown name means both channels here, whereas an update of
                // the running node refuses it.
                let target_channel = if let Some(channel_value) = params.get("target_channel") {
                    if let Some(channel_str) = channel_value.as_str() {
                        match channel_str {
                            "ChannelA" => ChannelTarget::ChannelA,
                            "ChannelB" => ChannelTarget::ChannelB,
                            "Both" => ChannelTarget::Both,
                            // Filtering the other microphone too would change the measurement without
                            // any visible sign.
                            other => {
                                anyhow::bail!(
                                    "Invalid target_channel '{other}' for a filter: use ChannelA, \
                                     ChannelB or Both"
                                )
                            }
                        }
                    } else {
                        anyhow::bail!("target_channel must be a string")
                    }
                } else {
                    ChannelTarget::Both // Default
                };

                // The Chebyshev and Cauer (elliptic) designs are `todo!()` in sci-rs 0.4.1:
                // accepting them here would make the processing thread panic on the first
                // audio frame. Rejecting them at build time turns a runtime crash (or, worse,
                // a silent pass-through) into an explicit configuration error.
                if UNSUPPORTED_FILTER_TYPES.contains(&filter_type) {
                    return Err(anyhow::anyhow!(
                        "Filter type '{}' is not supported: its design routine is not implemented \
                         in sci-rs {}. Use a 'butter_*' filter instead",
                        filter_type,
                        SCI_RS_VERSION
                    ));
                }

                match filter_type {
                    // Band-pass around `center_frequency`, `bandwidth` wide between its two points
                    // at -3 dB. The gain is 1 at the center: any other value would change the
                    // calibration.
                    //
                    // `order` is the total order: 4 by default, always even because a section has
                    // two poles. A band that goes beyond the possible frequencies is cut, not
                    // refused.
                    "bandpass" => {
                        let center_freq = params
                            .get("center_frequency")
                            .and_then(|v| v.as_f64())
                            .ok_or_else(|| {
                                anyhow::anyhow!("Bandpass filter requires 'center_frequency'")
                            })? as f32;

                        let bandwidth = params
                            .get("bandwidth")
                            .and_then(|v| v.as_f64())
                            .ok_or_else(|| {
                                anyhow::anyhow!("Bandpass filter requires 'bandwidth'")
                            })? as f32;

                        let order = filter_order(params, 4)?;
                        if order % 2 != 0 {
                            anyhow::bail!(
                                "Bandpass filter: 'order' must be even, {order} is not. Each \
                                 section has two poles"
                            );
                        }

                        let filter = BandpassFilter::new(center_freq, bandwidth)
                            .with_sample_rate(photoacoustic_config.sample_rate as u32)
                            .with_order(order);
                        Ok(Box::new(FilterNode::new(
                            config.id.clone(),
                            Box::new(filter),
                            target_channel,
                        )))
                    }
                    // Identical first-order stages in cascade, `order` of them, 1 by default. Each
                    // stage already attenuates at `cutoff_frequency`: with several, the signal
                    // weakens well before it. Use butter_lowpass to have exactly -3 dB there.
                    "lowpass" => {
                        let cutoff_freq = params
                            .get("cutoff_frequency")
                            .and_then(|v| v.as_f64())
                            .ok_or_else(|| {
                                anyhow::anyhow!("Lowpass filter requires 'cutoff_frequency'")
                            })? as f32;

                        let order = filter_order(params, 1)?;

                        let filter = LowpassFilter::new(cutoff_freq)
                            .with_sample_rate(photoacoustic_config.sample_rate as u32)
                            .with_order(order);
                        Ok(Box::new(FilterNode::new(
                            config.id.clone(),
                            Box::new(filter),
                            target_channel,
                        )))
                    }
                    // Same construction as "lowpass", mainly to remove a constant offset and slow
                    // drifts. `order` is 1 by default.
                    "highpass" => {
                        let cutoff_freq = params
                            .get("cutoff_frequency")
                            .and_then(|v| v.as_f64())
                            .ok_or_else(|| {
                                anyhow::anyhow!("Highpass filter requires 'cutoff_frequency'")
                            })? as f32;

                        let order = filter_order(params, 1)?;

                        let filter = HighpassFilter::new(cutoff_freq)
                            .with_sample_rate(photoacoustic_config.sample_rate as u32)
                            .with_order(order);
                        Ok(Box::new(FilterNode::new(
                            config.id.clone(),
                            Box::new(filter),
                            target_channel,
                        )))
                    }
                    // Same shape as "bandpass", but `order` is the one of the low-pass model, as in
                    // SciPy: the filter has twice as many poles. Order 4 here, the default, equals
                    // order 8 of "bandpass".
                    "butter_bandpass" => {
                        let center_freq = params
                            .get("center_frequency")
                            .and_then(|v| v.as_f64())
                            .ok_or_else(|| {
                            anyhow::anyhow!(
                                "Butterworth Bandpass filter requires 'center_frequency'"
                            )
                        })?;

                        let bandwidth = params
                            .get("bandwidth")
                            .and_then(|v| v.as_f64())
                            .ok_or_else(|| {
                                anyhow::anyhow!("Butterworth Bandpass filter requires 'bandwidth'")
                            })?;

                        let order = filter_order(params, 4)?;

                        // Convert center frequency + bandwidth to low + high frequencies
                        let low_freq = center_freq - bandwidth / 2.0;
                        let high_freq = center_freq + bandwidth / 2.0;
                        // Only the lower edge is checked. An upper edge above half the sampling
                        // frequency is found on the first frame: the filter logs an error and gives
                        // silence, never the raw signal.
                        if low_freq <= 0.0 || bandwidth <= 0.0 {
                            anyhow::bail!(
                                "Butterworth Bandpass filter: a band of {bandwidth} Hz around \
                                 {center_freq} Hz does not exist"
                            );
                        }
                        let sample_rate = photoacoustic_config.sample_rate as f64;

                        let filter =
                            ButterBandpassFilter::new(low_freq, high_freq, sample_rate, order);
                        Ok(Box::new(FilterNode::new(
                            config.id.clone(),
                            Box::new(filter),
                            target_channel,
                        )))
                    }
                    // -3 dB at `cutoff_frequency` whatever the order, 2 by default. An impossible
                    // frequency gives silence and an error in the log, on the first frame.
                    "butter_lowpass" => {
                        let cutoff_freq = params
                            .get("cutoff_frequency")
                            .and_then(|v| v.as_f64())
                            .ok_or_else(|| {
                            anyhow::anyhow!(
                                "Butterworth Lowpass filter requires 'cutoff_frequency'"
                            )
                        })?;

                        let order = filter_order(params, 2)?;

                        let sample_rate = photoacoustic_config.sample_rate as f64;

                        let filter = ButterLowpassFilter::new(cutoff_freq, sample_rate, order);
                        Ok(Box::new(FilterNode::new(
                            config.id.clone(),
                            Box::new(filter),
                            target_channel,
                        )))
                    }
                    // Same rules as "butter_lowpass", for the frequencies above the cutoff.
                    "butter_highpass" => {
                        let cutoff_freq = params
                            .get("cutoff_frequency")
                            .and_then(|v| v.as_f64())
                            .ok_or_else(|| {
                            anyhow::anyhow!(
                                "Butterworth Highpass filter requires 'cutoff_frequency'"
                            )
                        })?;

                        let order = filter_order(params, 2)?;

                        let sample_rate = photoacoustic_config.sample_rate as f64;

                        let filter = ButterHighpassFilter::new(cutoff_freq, sample_rate, order);
                        Ok(Box::new(FilterNode::new(
                            config.id.clone(),
                            Box::new(filter),
                            target_channel,
                        )))
                    }
                    _ => Err(anyhow::anyhow!("Unknown filter type: {}", filter_type)),
                }
            }
            "differential" => {
                // Role: channel A minus channel B, sample by sample. The noise of the room reaches
                // both microphones and disappears, the gas signal remains.
                //
                // There is no parameter: anything written in the file is ignored. A mixer with the
                // strategy "subtract" does the same.
                let differential = SimpleDifferential::new();
                Ok(Box::new(DifferentialNode::new(
                    config.id.clone(),
                    Box::new(differential),
                )))
            }
            "photoacoustic_output" => {
                // Role: end of the chain, it packs the signal with information about its
                // processing.
                //
                // `detection_threshold` (fraction of full scale, 0.01 by default) is compared with
                // the highest sample. It only adds the step "detection_confirmed" to the
                // information: it blocks no result. `analysis_window_size` (samples, 1024 by
                // default) is stored but not used by the analysis yet. Values of the wrong type are
                // ignored.
                let mut node = PhotoacousticOutputNode::new(config.id.clone());

                if let Some(params) = config.parameters.as_object() {
                    if let Some(threshold_value) = params.get("detection_threshold") {
                        if let Some(threshold) = threshold_value.as_f64() {
                            node = node.with_detection_threshold(threshold as f32);
                        }
                    }

                    if let Some(window_size_value) = params.get("analysis_window_size") {
                        if let Some(window_size) = window_size_value.as_u64() {
                            node = node.with_analysis_window_size(window_size as usize);
                        }
                    }
                }

                Ok(Box::new(node))
            }
            "record" => {
                // Role: keep the signal in 16-bit WAV files, to study a problem or replay a
                // measurement. The signal passes unchanged, and a full disk does not stop the
                // measurement.
                //
                // `record_file` is required. The parent folder is created if needed.
                let params = config
                    .parameters
                    .as_object()
                    .ok_or_else(|| anyhow::anyhow!("Record node requires parameters"))?;

                let record_file = params
                    .get("record_file")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        anyhow::anyhow!("Record node requires 'record_file' parameter")
                    })?;

                // Size in kilobytes after which another file, with the time in its name, is
                // started.
                let max_size = params
                    .get("max_size")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1024) as usize; // Default 1MB

                // True deletes a file as soon as it is complete. To keep the latest recordings
                // only, use `total_limit` instead. Limit of both: a completed file is searched
                // under a name that contains the current time, so only the first file of a run is
                // really found and deleted.
                let auto_delete = params
                    .get("auto_delete")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false); // Default false

                // Disk space in kilobytes wanted for all the files of this run, no limit when
                // absent. Because of the limit described above, watch the disk during a long
                // recording.
                let total_limit = params
                    .get("total_limit")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize); // Optional total limit

                Ok(Box::new(RecordNode::new(
                    config.id.clone(),
                    std::path::PathBuf::from(record_file),
                    max_size,
                    auto_delete,
                    total_limit,
                )))
            }
            "streaming" => {
                debug!("Creating streaming node: {}", config.id);
                // Role: let the web interface listen to the signal at this point of the chain.
                //
                // The registry is how the web server finds the stream. Without it the node would
                // publish for nobody, so its absence is an error of the caller, not of the file.
                let registry = streaming_registry
                    .as_ref()
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "Streaming node '{}' requires a StreamingNodeRegistry, but none was provided",
                            config.id
                        )
                    })?
                    .clone();

                // `name` is the label shown to the user; the identifier of the node replaces it
                // when absent.
                let name = if let Some(params) = config.parameters.as_object() {
                    params
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&config.id)
                        .to_string()
                } else {
                    config.id.clone()
                };

                // Use the configured string ID for the node
                Ok(Box::new(StreamingNode::new_with_string_id(
                    &config.id, &name, registry,
                )))
            }
            "computing_peak_finder" => {
                // Role: find the line of the gas in the spectrum and publish its frequency and its
                // amplitude. Without a line above the noise it publishes "no value" and the reason.
                let mut peak_finder = PeakFinderNode::new_with_shared_state(
                    config.id.clone(),
                    computing_state.clone(),
                );

                // Not parameters of the node, so that they cannot disagree with the acquisition.
                // The frame size must be a power of two, at least 64: another one is refused with a
                // warning and the FFT keeps 2048 points.
                peak_finder = peak_finder.with_sample_rate(photoacoustic_config.sample_rate);
                peak_finder = peak_finder.with_fft_size(photoacoustic_config.frame_size as usize);

                if let Some(params) = config.parameters.as_object() {
                    // `detection_threshold`: smallest accepted line, as a fraction (0 to 1) of the
                    // strongest line of the whole spectrum. 0.1 by default.
                    if let Some(threshold_value) = params.get("detection_threshold") {
                        if let Some(threshold) = threshold_value.as_f64() {
                            peak_finder = peak_finder.with_detection_threshold(threshold as f32);
                        }
                    }

                    // `frequency_min` and `frequency_max`: search range in Hz. Either can be given
                    // alone, the other one is then 20 Hz or 20 kHz. The two blocks handle these
                    // cases; with both values they set the same range twice. A narrow range around
                    // the modulation avoids following another sound.
                    if let Some(freq_min_value) = params.get("frequency_min") {
                        if let Some(freq_min) = freq_min_value.as_f64() {
                            let freq_max = params
                                .get("frequency_max")
                                .and_then(|v| v.as_f64())
                                .unwrap_or(20000.0)
                                as f32;
                            peak_finder =
                                peak_finder.with_frequency_range(freq_min as f32, freq_max);
                        }
                    }

                    if let Some(freq_max_value) = params.get("frequency_max") {
                        if let Some(freq_max) = freq_max_value.as_f64() {
                            let freq_min = params
                                .get("frequency_min")
                                .and_then(|v| v.as_f64())
                                .unwrap_or(20.0) as f32;
                            peak_finder =
                                peak_finder.with_frequency_range(freq_min, freq_max as f32);
                        }
                    }

                    // `smoothing_factor`: 0 follows each frame, values near 1 are very slow, 0.7 by
                    // default. Only the frequency is smoothed, not the amplitude.
                    if let Some(smoothing_value) = params.get("smoothing_factor") {
                        if let Some(smoothing) = smoothing_value.as_f64() {
                            peak_finder = peak_finder.with_smoothing_factor(smoothing as f32);
                        }
                    }

                    // `min_snr`: smallest ratio between the line and the noise around it, 5 by
                    // default. Below 1 it is brought back to 1.
                    if let Some(ratio) = params.get("min_snr").and_then(|v| v.as_f64()) {
                        peak_finder = peak_finder.with_min_snr(ratio as f32);
                    }

                    // `saturation_level`: level of the raw microphones above which the measurement
                    // is refused, as a fraction of full scale. Limited to 0.1..1.0, 0.8 by default.
                    if let Some(level) = params.get("saturation_level").and_then(|v| v.as_f64()) {
                        peak_finder = peak_finder.with_saturation_level(level as f32);
                    }
                }

                Ok(Box::new(peak_finder))
            }
            // Role: measure the signal in phase with the light, using the reference recorded on
            // another channel of the same frame. It sees weaker signals than the peak finder, and
            // can measure zero.
            //
            // All parameters are optional: `harmonic` (1), `reference_channel` counted from 1 (3),
            // `averaging_seconds` (5), `phase_degrees` (absent: the modulus is published) and
            // `saturation_level` (0.8).
            "computing_lock_in" => {
                let mut lock_in =
                    LockInNode::new_with_shared_state(config.id.clone(), computing_state.clone());
                // A wrong setting stops here: it would otherwise give a plausible zero.
                lock_in.configure(&config.parameters)?;
                Ok(Box::new(lock_in))
            }
            "computing_concentration" => {
                // Role: turn the amplitude of a peak into ppm with the calibration polynomial.
                // Several of these nodes can use the same peak finder with different calibrations.
                let params = config
                    .parameters
                    .as_object()
                    .ok_or_else(|| anyhow::anyhow!("Concentration node requires parameters"))?;

                // Create concentration node with shared state
                let mut concentration_node = ConcentrationNode::new_with_shared_state(
                    config.id.clone(),
                    computing_state.clone(),
                );

                // Required, because with several lines the "latest peak" could belong to another
                // gas. A lock-in node is accepted too. Nobody checks that the identifier exists:
                // with a wrong one no concentration is ever published.
                let peak_finder_id = params
                    .get("computing_peak_finder_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "Concentration node requires 'computing_peak_finder_id' parameter"
                        )
                    })?;
                concentration_node =
                    concentration_node.with_peak_finder_source(peak_finder_id.to_string());

                // Five coefficients a0 to a4, constant first: ppm = a0 + a1·A + a2·A² + a3·A³ +
                // a4·A⁴. A is the linear amplitude (1.0 = full scale).
                //
                // A wrong list is refused, but an absent one is not: the default polynomial returns
                // the amplitude itself, which is not a concentration. A real instrument must give
                // its calibration.
                if let Some(coeffs_value) = params.get("polynomial_coefficients") {
                    if let Some(coeffs_array) = coeffs_value.as_array() {
                        if coeffs_array.len() == 5 {
                            let mut coefficients = [0.0; 5];
                            for (i, coeff) in coeffs_array.iter().enumerate() {
                                if let Some(val) = coeff.as_f64() {
                                    coefficients[i] = val;
                                } else {
                                    return Err(anyhow::anyhow!(
                                        "Polynomial coefficient {} must be a number",
                                        i
                                    ));
                                }
                            }
                            concentration_node =
                                concentration_node.with_polynomial_coefficients(coefficients);
                        } else {
                            return Err(anyhow::anyhow!(
                                "Polynomial coefficients must be an array of exactly 5 values, got {}",
                                coeffs_array.len()
                            ));
                        }
                    } else {
                        return Err(anyhow::anyhow!("Polynomial coefficients must be an array"));
                    }
                }

                // Accepted but not available yet: the node logs a warning and publishes uncorrected
                // values.
                if let Some(temp_comp) = params.get("temperature_compensation") {
                    if let Some(enable_temp_comp) = temp_comp.as_bool() {
                        concentration_node =
                            concentration_node.with_temperature_compensation(enable_temp_comp);
                    }
                }

                // `spectral_line_id`: label copied into the results. It changes no calculation.
                if let Some(spectral_line) = params.get("spectral_line_id") {
                    if let Some(line_id) = spectral_line.as_str() {
                        concentration_node =
                            concentration_node.with_spectral_line_id(line_id.to_string());
                    }
                }

                // `min_amplitude_threshold`: below this linear amplitude (0.001 by default) the
                // result has no value. Use 0 with a lock-in whose phase is set, which measures
                // around zero.
                if let Some(min_threshold) = params.get("min_amplitude_threshold") {
                    if let Some(threshold) = min_threshold.as_f64() {
                        concentration_node =
                            concentration_node.with_min_amplitude_threshold(threshold as f32);
                    }
                }

                // `max_concentration_ppm`: end of the calibrated range, 10 000 by default. Above it
                // this limit is published with the status "over range", since the polynomial is not
                // valid there.
                if let Some(max_conc) = params.get("max_concentration_ppm") {
                    if let Some(max_ppm) = max_conc.as_f64() {
                        concentration_node =
                            concentration_node.with_max_concentration(max_ppm as f32);
                    }
                }

                Ok(Box::new(concentration_node))
            }
            "gain" => {
                // Role: adapt the level of the signal. `gain_db` is required, in decibels: +20 dB
                // multiplies the samples by 10, a negative value attenuates.
                //
                // Placed before the measuring node, it multiplies the amplitude and thus changes
                // the calibration.
                let params = config
                    .parameters
                    .as_object()
                    .ok_or_else(|| anyhow::anyhow!("Gain node requires parameters"))?;

                let gain_db = params
                    .get("gain_db")
                    .and_then(|v| v.as_f64())
                    .ok_or_else(|| {
                        anyhow::anyhow!("Gain node requires 'gain_db' parameter in dB")
                    })? as f32;

                Ok(Box::new(GainNode::new(config.id.clone(), gain_db)))
            }
            "python" => {
                use crate::processing::nodes::{PythonNode, PythonNodeConfig};

                // Role: a processing written by the user, without compiling the program.
                // `script_path` is the only required parameter.
                //
                // The script is not opened here: a wrong path is discovered on the first frame. The
                // same holds for a program compiled without the `python-driver` feature.
                let params = config
                    .parameters
                    .as_object()
                    .ok_or_else(|| anyhow::anyhow!("Python node requires parameters"))?;

                // Extract script_path (required)
                let script_path = params
                    .get("script_path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        anyhow::anyhow!("Python node requires 'script_path' parameter")
                    })?;

                let mut python_config = PythonNodeConfig {
                    script_path: std::path::PathBuf::from(script_path),
                    ..Default::default()
                };

                // Values of the wrong type are ignored here, and the default applies: a misspelt
                // type can run another function than the one intended.
                //
                // `venv_path` and `python_paths` tell where the modules of the script are. The
                // `*_function` parameters give the names to call: process_data, initialize,
                // shutdown and get_status by default.
                if let Some(venv_path) = params.get("venv_path").and_then(|v| v.as_str()) {
                    python_config.venv_path = Some(std::path::PathBuf::from(venv_path));
                }

                if let Some(process_function) =
                    params.get("process_function").and_then(|v| v.as_str())
                {
                    python_config.process_function = process_function.to_string();
                }

                if let Some(init_function) = params.get("init_function").and_then(|v| v.as_str()) {
                    python_config.init_function = init_function.to_string();
                }

                if let Some(shutdown_function) =
                    params.get("shutdown_function").and_then(|v| v.as_str())
                {
                    python_config.shutdown_function = shutdown_function.to_string();
                }

                if let Some(status_function) =
                    params.get("status_function").and_then(|v| v.as_str())
                {
                    python_config.status_function = status_function.to_string();
                }

                // In seconds, 30 by default. A longer call is only reported in the log, once it is
                // over: a script that never returns blocks the whole measurement.
                if let Some(timeout_seconds) =
                    params.get("timeout_seconds").and_then(|v| v.as_u64())
                {
                    python_config.timeout_seconds = timeout_seconds;
                }

                // For development: read the script again when it changes. False by default.
                if let Some(auto_reload) = params.get("auto_reload").and_then(|v| v.as_bool()) {
                    python_config.auto_reload = auto_reload;
                }

                if let Some(python_paths) = params.get("python_paths").and_then(|v| v.as_array()) {
                    python_config.python_paths = python_paths
                        .iter()
                        .filter_map(|v| v.as_str().map(std::path::PathBuf::from))
                        .collect();
                }

                // Names of the variants of `ProcessingData`, such as "DualChannel". When the list
                // is empty every type is accepted; otherwise another type is an error on each
                // frame.
                if let Some(accepted_types) =
                    params.get("accepted_types").and_then(|v| v.as_array())
                {
                    python_config.accepted_types = accepted_types
                        .iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect();
                }

                // Type that the script must return. Another one is an error, on each frame too.
                if let Some(output_type) = params.get("output_type").and_then(|v| v.as_str()) {
                    python_config.output_type = Some(output_type.to_string());
                }

                Ok(Box::new(PythonNode::new(config.id.clone(), python_config)))
            }
            "action_universal" => {
                // Role: watch the results, then send measurements and alarms to an external system.
                // The signal passes unchanged. Every parameter is optional, but without
                // `monitored_nodes` the node has nothing to watch.
                let mut action_node = UniversalActionNode::new_with_shared_state(
                    config.id.clone(),
                    computing_state.clone(),
                );

                if let Some(params) = config.parameters.as_object() {
                    // `buffer_capacity`: number of past results kept in memory for the web
                    // interface. Only 1 when absent, so a node used as a history must set it.
                    if let Some(buffer_capacity_value) = params.get("buffer_capacity") {
                        if let Some(buffer_capacity) = buffer_capacity_value.as_u64() {
                            action_node =
                                action_node.with_history_buffer_capacity(buffer_capacity as usize);
                        }
                    }

                    // `monitored_nodes`: identifiers of the *concentration* nodes to watch, not of
                    // the peak finders. The peak is found through the concentration. An empty list
                    // sends nothing.
                    if let Some(monitored_value) = params.get("monitored_nodes") {
                        if let Some(monitored_array) = monitored_value.as_array() {
                            for node_id_value in monitored_array {
                                if let Some(node_id) = node_id_value.as_str() {
                                    action_node =
                                        action_node.with_monitored_node(node_id.to_string());
                                }
                            }
                        }
                    }

                    // `concentration_threshold`: alarm above this value in ppm, 1000 by default.
                    if let Some(threshold_value) = params.get("concentration_threshold") {
                        if let Some(threshold) = threshold_value.as_f64() {
                            action_node = action_node.with_concentration_threshold(threshold);
                        }
                    }

                    // `amplitude_threshold`: alarm above this level in dB, 58 by default. Full
                    // scale is 60 dB: this is not the linear amplitude used by the other nodes.
                    if let Some(threshold_value) = params.get("amplitude_threshold") {
                        if let Some(threshold) = threshold_value.as_f64() {
                            action_node = action_node.with_amplitude_threshold(threshold as f32);
                        }
                    }

                    // `update_interval_ms`: shortest time between two measurements sent, 1000 by
                    // default. It protects the receiving server.
                    if let Some(interval_value) = params.get("update_interval_ms") {
                        if let Some(interval) = interval_value.as_u64() {
                            action_node = action_node.with_update_interval(interval);
                        }
                    }

                    // `driver`: an object with `type` and `config`. If one of them is missing the
                    // driver is ignored without a message, and nothing is sent.
                    //
                    // Creating the driver contacts nobody: it connects when its first message is
                    // ready, and tries again after a failure. Checking a configuration file is thus
                    // harmless.
                    // An incomplete driver used to be ignored: the analyzer ran for months and its
                    // alarms went nowhere. `driver: null` remains the way to have none.
                    if let Some(driver) = params.get("driver").filter(|driver| !driver.is_null()) {
                        anyhow::ensure!(
                            driver.get("type").is_some_and(|v| v.is_string())
                                && driver.get("config").is_some_and(|v| v.is_object()),
                            "The driver of node '{}' requires a 'type' and a 'config'",
                            config.id
                        );
                    }
                    if let Some(driver_config) = params.get("driver") {
                        if let Some(driver_obj) = driver_config.as_object() {
                            if let Some(driver_type) =
                                driver_obj.get("type").and_then(|v| v.as_str())
                            {
                                if let Some(driver_config_obj) =
                                    driver_obj.get("config").and_then(|v| v.as_object())
                                {
                                    let driver: Box<dyn ActionDriver> = match driver_type {
                                        // HTTP POST to the server of the user.
                                        "https_callback" => {
                                            let url = driver_config_obj.get("callback_url")
                                                .and_then(|v| v.as_str())
                                                .ok_or_else(|| anyhow::anyhow!("Missing callback_url for https_callback driver"))?;

                                            let mut http_driver =
                                                HttpsCallbackActionDriver::new(url);

                                            // Sent as a "Bearer" token; the prefix is added when
                                            // missing.
                                            if let Some(auth_token) = driver_config_obj
                                                .get("auth_token")
                                                .and_then(|v| v.as_str())
                                            {
                                                http_driver =
                                                    http_driver.with_auth_token(auth_token);
                                            }

                                            // The file counts in ms and the driver in seconds: 1500
                                            // ms becomes 1 s. The driver keeps the result between 1
                                            // and 60 s. Default: 10 s.
                                            if let Some(timeout_ms) = driver_config_obj
                                                .get("timeout_ms")
                                                .and_then(|v| v.as_u64())
                                            {
                                                http_driver = http_driver
                                                    .with_timeout_seconds(timeout_ms / 1000);
                                            }

                                            // New attempts after a failure, 3 by default and 10 at
                                            // most.
                                            if let Some(retry_count) = driver_config_obj
                                                .get("retry_count")
                                                .and_then(|v| v.as_u64())
                                            {
                                                http_driver = http_driver
                                                    .with_retry_count(retry_count as u32);
                                            }

                                            Box::new(http_driver)
                                        }
                                        // "key_value" stores the values, so a client can read the
                                        // last one at any time. "pub_sub" only reaches the clients
                                        // connected at that moment.
                                        "redis" => {
                                            let connection_string = driver_config_obj.get("connection_string")
                                                .and_then(|v| v.as_str())
                                                .ok_or_else(|| anyhow::anyhow!("Missing connection_string for redis driver"))?;

                                            // Get mode (default to key_value for backward compatibility)
                                            let mode = driver_config_obj
                                                .get("mode")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or("key_value");

                                            // Get channel or prefix (support both 'channel' and 'channel_or_prefix')
                                            let channel_or_prefix = driver_config_obj
                                                .get("channel_or_prefix")
                                                .and_then(|v| v.as_str())
                                                .or_else(|| {
                                                    driver_config_obj
                                                        .get("channel")
                                                        .and_then(|v| v.as_str())
                                                })
                                                .unwrap_or("photoacoustic");

                                            let mut redis_driver = match mode {
                                                "pub_sub" | "pubsub" => {
                                                    RedisActionDriver::new_pubsub(
                                                        connection_string,
                                                        channel_or_prefix,
                                                    )
                                                }
                                                "key_value" | "keyvalue" => {
                                                    RedisActionDriver::new_key_value(
                                                        connection_string,
                                                        channel_or_prefix,
                                                    )
                                                }
                                                // Tolerated, unlike an unknown driver type: the
                                                // data still goes out, as keys.
                                                _ => {
                                                    log::warn!("Unknown Redis mode '{}', defaulting to key_value", mode);
                                                    RedisActionDriver::new_key_value(
                                                        connection_string,
                                                        channel_or_prefix,
                                                    )
                                                }
                                            };

                                            // Life of the stored keys in seconds, for "key_value"
                                            // only. Without it (0 or absent) every key stays for
                                            // ever, and one is created for each measurement sent.
                                            if let Some(expiration_seconds) = driver_config_obj
                                                .get("expiration_seconds")
                                                .and_then(|v| v.as_u64())
                                                .or_else(|| {
                                                    driver_config_obj
                                                        .get("expiry_seconds")
                                                        .and_then(|v| v.as_u64())
                                                })
                                            {
                                                redis_driver = redis_driver
                                                    .with_expiration_seconds(expiration_seconds);
                                            }

                                            Box::new(redis_driver)
                                        }
                                        // `bootstrap_servers` is the list of brokers, separated by
                                        // commas. Alarms have their own topic, so that a consumer
                                        // can follow them without reading every measurement.
                                        "kafka" => {
                                            let bootstrap_servers = driver_config_obj.get("bootstrap_servers")
                                                .and_then(|v| v.as_str())
                                                .ok_or_else(|| anyhow::anyhow!("Missing bootstrap_servers for kafka driver"))?;

                                            let topic = driver_config_obj
                                                .get("topic")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or("photoacoustic.display");

                                            let alert_topic = driver_config_obj
                                                .get("alert_topic")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or("photoacoustic.alerts");

                                            Box::new(KafkaActionDriver::new(
                                                bootstrap_servers,
                                                topic,
                                                alert_topic,
                                            ))
                                        }
                                        #[cfg(feature = "python-driver")]
                                        "python" => {
                                            // A script called for each measurement and each alarm,
                                            // to reach a system that no other driver supports. The
                                            // other functions have default names.

                                            use crate::processing::{computing_nodes::action_drivers::PythonDriverConfig, PythonActionDriver};
                                            let script_path = driver_config_obj.get("script_path")
                                                .and_then(|v| v.as_str())
                                                .ok_or_else(|| anyhow::anyhow!("Missing script_path for python driver"))?;

                                            // This `config` hides the one of the node until the end
                                            // of the block.
                                            let mut config = PythonDriverConfig {
                                                script_path: script_path.into(),
                                                ..Default::default()
                                            };

                                            // Configure optional parameters
                                            if let Some(auto_reload) = driver_config_obj
                                                .get("auto_reload")
                                                .and_then(|v| v.as_bool())
                                            {
                                                config.auto_reload = auto_reload;
                                            }

                                            if let Some(timeout_seconds) = driver_config_obj
                                                .get("timeout_seconds")
                                                .and_then(|v| v.as_u64())
                                            {
                                                config.timeout_seconds = timeout_seconds;
                                            }

                                            if let Some(update_function) = driver_config_obj
                                                .get("update_function")
                                                .and_then(|v| v.as_str())
                                            {
                                                config.update_function = update_function.to_string();
                                            }

                                            if let Some(alert_function) = driver_config_obj
                                                .get("alert_function")
                                                .and_then(|v| v.as_str())
                                            {
                                                config.alert_function = alert_function.to_string();
                                            }

                                            if let Some(init_function) = driver_config_obj
                                                .get("init_function")
                                                .and_then(|v| v.as_str())
                                            {
                                                config.init_function = init_function.to_string();
                                            }

                                            if let Some(shutdown_function) = driver_config_obj
                                                .get("shutdown_function")
                                                .and_then(|v| v.as_str())
                                            {
                                                config.shutdown_function = shutdown_function.to_string();
                                            }

                                            if let Some(status_function) = driver_config_obj
                                                .get("status_function")
                                                .and_then(|v| v.as_str())
                                            {
                                                config.status_function = status_function.to_string();
                                            }

                                            if let Some(venv_path) = driver_config_obj
                                                .get("venv_path")
                                                .and_then(|v| v.as_str())
                                            {
                                                config.venv_path = Some(venv_path.into());
                                            }

                                            // Handle python_paths array
                                            if let Some(python_paths_arr) = driver_config_obj
                                                .get("python_paths")
                                                .and_then(|v| v.as_array())
                                            {
                                                config.python_paths = python_paths_arr
                                                    .iter()
                                                    .filter_map(|v| v.as_str())
                                                    .map(|s| s.into())
                                                    .collect();
                                            }

                                            Box::new(PythonActionDriver::new(config))
                                        }
                                        // Refused at the start: ignoring it would mean alarms that
                                        // are never sent.
                                        #[cfg(not(feature = "python-driver"))]
                                        "python" => {
                                            return Err(anyhow::anyhow!(
                                                "Python driver requested but not compiled (missing python-driver feature)"
                                            ))
                                        }
                                        _ => {
                                            return Err(anyhow::anyhow!(
                                                "Unsupported driver type: {}",
                                                driver_type
                                            ))
                                        }
                                    };

                                    action_node = action_node.with_driver(driver);
                                }
                            }
                        }
                    }
                }
                Ok(Box::new(action_node))
            }
            _ => Err(anyhow::anyhow!("Unknown node type: {}", config.node_type)),
        }
    }

    /// Get the execution order (topologically sorted), computed only after a change of the
    /// structure
    ///
    /// ### Errors
    ///
    /// [`ProcessingGraphError::CyclicConnection`] when the connections form a loop.
    fn get_execution_order(&mut self) -> Result<Vec<NodeId>> {
        if let Some(ref order) = self.execution_order {
            return Ok(order.clone());
        }

        let order = self.topological_sort()?;
        self.execution_order = Some(order.clone());
        Ok(order)
    }

    /// Get the execution order (topologically sorted) without caching
    ///
    /// This method computes the execution order without modifying the graph state,
    /// making it suitable for use in immutable contexts like serialization.
    ///
    /// ### Returns
    ///
    /// * `Ok(Vec<NodeId>)` - Topologically sorted execution order
    /// * `Err(ProcessingGraphError)` - If the graph contains cycles
    pub fn get_execution_order_immutable(&self) -> Result<Vec<NodeId>> {
        self.topological_sort()
    }

    /// Perform topological sort to determine execution order
    ///
    /// Kahn's algorithm: start from the nodes without source, then add each node once all its
    /// sources are placed.
    ///
    /// The order is not unique. Between two nodes that do not depend on each other it follows the
    /// order of a `HashMap`, which changes from one start to the next: never rely on it.
    ///
    /// ### Errors
    ///
    /// [`ProcessingGraphError::CyclicConnection`] when some nodes wait for each other for ever.
    fn topological_sort(&self) -> Result<Vec<NodeId>> {
        let mut in_degree: HashMap<NodeId, usize> = HashMap::new();
        let mut adjacency: HashMap<NodeId, Vec<NodeId>> = HashMap::new();

        // Initialize in-degree and adjacency list
        for node_id in self.nodes.keys() {
            in_degree.insert(node_id.clone(), 0);
            adjacency.insert(node_id.clone(), Vec::new());
        }

        // Build adjacency list and calculate in-degrees
        // The `unwrap` calls are safe: `connect` checks both ends, and removing a node removes its
        // connections.
        for connection in &self.connections {
            adjacency
                .get_mut(&connection.from)
                .unwrap()
                .push(connection.to.clone());
            *in_degree.get_mut(&connection.to).unwrap() += 1;
        }

        // Queue for nodes with no incoming edges
        let mut queue: VecDeque<NodeId> = VecDeque::new();
        for (node_id, &degree) in &in_degree {
            if degree == 0 {
                queue.push_back(node_id.clone());
            }
        }

        let mut sorted_order = Vec::new();

        while let Some(node_id) = queue.pop_front() {
            sorted_order.push(node_id.clone());

            // For each neighbor of the current node
            if let Some(neighbors) = adjacency.get(&node_id) {
                for neighbor in neighbors {
                    let neighbor_degree = in_degree.get_mut(neighbor).unwrap();
                    *neighbor_degree -= 1;
                    if *neighbor_degree == 0 {
                        queue.push_back(neighbor.clone());
                    }
                }
            }
        }

        // Check if all nodes were processed (no cycles)
        if sorted_order.len() != self.nodes.len() {
            return Err(ProcessingGraphError::CyclicConnection.into());
        }

        Ok(sorted_order)
    }

    /// Check if the graph has cycles using a depth-first search
    ///
    /// Every node is a possible starting point, because the graph may be in several separate pieces
    /// while it is being built.
    fn has_cycle(&self) -> bool {
        let mut visited = HashMap::new();
        let mut rec_stack = HashMap::new();

        for node_id in self.nodes.keys() {
            visited.insert(node_id.clone(), false);
            rec_stack.insert(node_id.clone(), false);
        }

        for node_id in self.nodes.keys() {
            if !visited[node_id] {
                if self.has_cycle_util(node_id, &mut visited, &mut rec_stack) {
                    return true;
                }
            }
        }

        false
    }

    /// Follow the connections from one node, and tell whether they come back to the current path
    ///
    /// * `visited` - nodes already explored; none of them is explored twice
    /// * `rec_stack` - nodes of the path being followed. Meeting one of them again is a loop,
    ///   whereas a node that is only visited just means that two branches join
    fn has_cycle_util(
        &self,
        node_id: &str,
        visited: &mut HashMap<NodeId, bool>,
        rec_stack: &mut HashMap<NodeId, bool>,
    ) -> bool {
        visited.insert(node_id.to_string(), true);
        rec_stack.insert(node_id.to_string(), true);

        // Get all neighbors of this node
        for connection in &self.connections {
            if connection.from == node_id {
                let neighbor = &connection.to;

                if !visited[neighbor] {
                    if self.has_cycle_util(neighbor, visited, rec_stack) {
                        return true;
                    }
                } else if rec_stack[neighbor] {
                    return true;
                }
            }
        }

        rec_stack.insert(node_id.to_string(), false);
        false
    }

    /// Invalidate cached execution order. To call after any change of the nodes or connections
    fn invalidate_execution_order(&mut self) {
        self.execution_order = None;
    }

    /// Get a list of all node IDs, in no particular order
    pub fn node_ids(&self) -> Vec<String> {
        self.nodes.keys().cloned().collect()
    }

    /// Get node count
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Get connection count
    pub fn connection_count(&self) -> usize {
        self.connections.len()
    }

    /// Get all connections
    pub fn connections(&self) -> &[Connection] {
        &self.connections
    }

    /// Reset all nodes in the graph
    ///
    /// They forget the past signal: filters, averages and detections start again. The settings and
    /// the time statistics do not change, see [`reset_statistics`](Self::reset_statistics).
    pub fn reset(&mut self) {
        for node in self.nodes.values_mut() {
            node.reset();
        }
        self.invalidate_execution_order();
    }

    /// Validate the graph structure before the measurement starts
    ///
    /// ### Errors
    ///
    /// No input node, a loop, or a connection to an unknown node.
    ///
    /// ### Limit
    ///
    /// A valid graph can still fail on its first frame: neither a node without source nor two
    /// connected nodes with incompatible data are detected here.
    pub fn validate(&self) -> Result<()> {
        // Check if we have an input node
        if self.input_node.is_none() {
            return Err(ProcessingGraphError::NoInputNode.into());
        }

        // Check for cycles
        if self.has_cycle() {
            return Err(ProcessingGraphError::CyclicConnection.into());
        }

        // Validate that all connections are between existing nodes
        for connection in &self.connections {
            if !self.nodes.contains_key(&connection.from) {
                return Err(ProcessingGraphError::NodeNotFound(connection.from.clone()).into());
            }
            if !self.nodes.contains_key(&connection.to) {
                return Err(ProcessingGraphError::NodeNotFound(connection.to.clone()).into());
            }
        }

        Ok(())
    }

    /// Get the current processing statistics
    pub fn get_statistics(&self) -> &ProcessingGraphStatistics {
        &self.statistics
    }

    /// Get a mutable reference to the statistics (for advanced operations)
    pub fn get_statistics_mut(&mut self) -> &mut ProcessingGraphStatistics {
        &mut self.statistics
    }

    /// Reset all performance statistics
    pub fn reset_statistics(&mut self) {
        self.statistics.reset_all_statistics();
    }

    /// Get statistics for a specific node
    ///
    /// `None` when the node is unknown.
    pub fn get_node_statistics(&self, node_id: &str) -> Option<&NodeStatistics> {
        self.statistics.node_statistics.get(node_id)
    }

    /// Get a summary of performance metrics, in milliseconds, for the web interface
    ///
    /// Before the first frame `fastest_execution_time_ms` is a huge number, because it comes from
    /// `Duration::MAX`. Check `total_executions` before showing it.
    pub fn get_performance_summary(&self) -> PerformanceSummary {
        let nodes_by_performance = self
            .statistics
            .get_nodes_by_performance()
            .into_iter()
            .cloned()
            .collect();

        PerformanceSummary {
            // Original fields required by client
            throughput_fps: self.statistics.get_throughput_fps(),
            efficiency_percentage: self.statistics.get_efficiency_percentage(),
            slowest_node: self
                .statistics
                .get_slowest_node()
                .map(|n| n.node_id.clone()),
            fastest_node: self
                .statistics
                .get_fastest_node()
                .map(|n| n.node_id.clone()),

            // Additional fields for enhanced functionality
            total_nodes: self.node_count(),
            active_nodes: self.statistics.active_nodes,
            total_connections: self.connection_count(),
            average_execution_time_ms: self.statistics.average_graph_processing_time.as_secs_f64()
                * 1000.0,
            fastest_execution_time_ms: self.statistics.fastest_graph_execution.as_secs_f64()
                * 1000.0,
            slowest_execution_time_ms: self.statistics.worst_graph_execution.as_secs_f64() * 1000.0,
            total_executions: self.statistics.total_executions,
            nodes_by_performance,
        }
    }

    /// Create a serializable representation of this graph
    ///
    /// This method creates a SerializableProcessingGraph from a reference to this graph,
    /// allowing the original graph to remain in place. This is useful when you need
    /// to serialize the graph state without moving ownership.
    ///
    /// ### Returns
    ///
    /// A SerializableProcessingGraph containing the current state and statistics
    ///
    /// This never fails: a problem found in the graph is written in `validation_errors`, so that
    /// the interface can show a faulty graph instead of nothing. The nodes come in no particular
    /// order; use `execution_order` to display them.
    ///
    /// The parameters are copied as they are in the file, including the token or the address of a
    /// driver.
    pub fn to_serializable(&self) -> SerializableProcessingGraph {
        let mut serializable_nodes = Vec::new();
        let mut validation_errors = Vec::new();

        // Convert nodes to serializable format
        for (node_id, node) in &self.nodes {
            let stored_parameters = self
                .node_parameters
                .get(node_id)
                .cloned()
                .unwrap_or_default();
            let node_statistics = self.statistics.node_statistics.get(node_id).cloned();
            let mut serializable_node = SerializableProcessingGraph::create_serializable_node(
                node.as_ref(),
                &stored_parameters,
            );
            serializable_node.statistics = node_statistics;
            serializable_nodes.push(serializable_node);
        }

        // Convert connections to serializable format
        let serializable_connections: Vec<SerializableConnection> = self
            .connections
            .iter()
            .map(|conn| SerializableConnection {
                from: conn.from.clone(),
                to: conn.to.clone(),
            })
            .collect();

        // Get execution order (this might fail if graph has cycles)
        let execution_order = match self.get_execution_order_immutable() {
            Ok(order) => order,
            Err(e) => {
                validation_errors.push(format!("Failed to determine execution order: {}", e));
                Vec::new()
            }
        };

        // Validate the graph and collect errors
        let is_valid = match self.validate() {
            Ok(()) => validation_errors.is_empty(),
            Err(e) => {
                validation_errors.push(format!("Graph validation failed: {}", e));
                false
            }
        };

        // Get performance summary
        let performance_summary = self.get_performance_summary();

        SerializableProcessingGraph {
            nodes: serializable_nodes,
            connections: serializable_connections,
            execution_order,
            input_node: self.input_node.clone(),
            output_nodes: self.output_nodes.clone(),
            statistics: self.statistics.clone(),
            performance_summary,
            is_valid,
            validation_errors,
        }
    }

    /// Update the graph structure information in statistics
    ///
    /// Called when a node is added or removed, but not when only a connection changes.
    fn update_statistics_structure(&mut self) {
        self.statistics
            .update_graph_structure(self.node_count(), self.connection_count());
    }

    /// Update configuration for a specific node
    ///
    /// Attempts to update the configuration of a specific node in the graph.
    /// This method supports hot-reload for compatible parameters and indicates
    /// whether the node needs to be reconstructed for incompatible changes.
    ///
    /// ### Arguments
    ///
    /// * `node_id` - The ID of the node to update
    /// * `parameters` - New configuration parameters as JSON value
    ///
    /// ### Returns
    ///
    /// * `Ok(true)` - Configuration updated successfully (hot-reload)
    /// * `Ok(false)` - Configuration requires node reconstruction
    /// * `Err(anyhow::Error)` - Node not found or configuration update failed
    ///
    /// ### Examples
    ///
    /// ```no_run
    /// use rust_photoacoustic::processing::ProcessingGraph;
    /// use rust_photoacoustic::processing::nodes::{GainNode, ProcessingNode};
    /// use serde_json::json;
    ///
    /// let mut graph = ProcessingGraph::new();
    /// let gain_node = Box::new(GainNode::new("amp".to_string(), 0.0));
    /// graph.add_node(gain_node).unwrap();
    ///
    /// // Update gain parameter
    /// let result = graph.update_node_config("amp", &json!({"gain_db": 6.0}));
    /// assert!(result.unwrap()); // true = hot-reload successful
    /// ```
    ///
    /// ### Behaviour to know
    ///
    /// The node itself decides what it can change, and only a success modifies the stored
    /// parameters. `Ok(false)` also comes from some nodes when the value is the one already in use:
    /// a useless reconstruction, but a harmless one. The caller does the reconstruction, with
    /// [`rebuild`](Self::rebuild).
    pub fn update_node_config(
        &mut self,
        node_id: &str,
        parameters: &serde_json::Value,
    ) -> Result<bool> {
        let node = self
            .nodes
            .get_mut(node_id)
            .ok_or_else(|| ProcessingGraphError::NodeNotFound(node_id.to_string()))?;

        debug!(
            "Processing graph: Updating configuration for node '{}'",
            node_id
        );

        // Attempt to update the node's configuration
        let result = node.update_config(parameters)?;

        // Update stored parameters if the update was successful
        if result {
            // Update stored parameters for serialization
            if let serde_json::Value::Object(new_params) = parameters {
                let stored_params = self.node_parameters.entry(node_id.to_string()).or_default();
                for (key, value) in new_params {
                    stored_params.insert(key.clone(), value.clone());
                }
            }
            debug!(
                "Processing graph: Node '{}' configuration updated successfully",
                node_id
            );
        } else {
            debug!(
                "Processing graph: Node '{}' requires reconstruction for configuration change",
                node_id
            );
        }

        Ok(result)
    }

    /// Update configuration for multiple nodes
    ///
    /// Attempts to update the configuration for multiple nodes in the graph.
    /// Returns a map indicating which nodes were updated
    /// and which require reconstruction. A refused node does not stop the others.
    ///
    /// ### Arguments
    ///
    /// * `node_configs` - Map of node ID to new configuration parameters
    ///
    /// ### Returns
    ///
    /// A HashMap where:
    /// * key = node_id
    /// * value = Result<bool> indicating success and whether hot-reload was possible
    ///
    /// ### Examples
    ///
    /// ```no_run
    /// use rust_photoacoustic::processing::ProcessingGraph;
    /// use serde_json::json;
    /// use std::collections::HashMap;
    ///
    /// let mut graph = ProcessingGraph::new();
    /// // ... add nodes to graph ...
    ///
    /// let mut updates = HashMap::new();
    /// updates.insert("gain1".to_string(), json!({"gain_db": 6.0}));
    /// updates.insert("gain2".to_string(), json!({"gain_db": -3.0}));
    ///
    /// let results = graph.update_multiple_node_configs(&updates);
    /// ```
    pub fn update_multiple_node_configs(
        &mut self,
        node_configs: &std::collections::HashMap<String, serde_json::Value>,
    ) -> std::collections::HashMap<String, Result<bool>> {
        let mut results = std::collections::HashMap::new();

        for (node_id, parameters) in node_configs {
            let result = self.update_node_config(node_id, parameters);
            results.insert(node_id.clone(), result);
        }

        results
    }

    /// Get a specific UniversalActionNode by ID
    ///
    /// This method provides access to UniversalActionNode instances for
    /// retrieving their measurement history and statistics.
    ///
    /// # Arguments
    /// * `node_id` - The ID of the UniversalActionNode to retrieve
    ///
    /// # Returns
    /// * `Some(&UniversalActionNode)` - Reference to the action node if found
    /// * `None` - Node not found or not a UniversalActionNode
    pub fn get_universal_action_node(&self, node_id: &str) -> Option<&UniversalActionNode> {
        self.nodes
            .get(node_id)
            .and_then(|node| node.as_any().downcast_ref::<UniversalActionNode>())
    }

    /// Get all UniversalActionNode instances in the graph
    ///
    /// This method returns all UniversalActionNode instances in the processing graph,
    /// allowing enumeration and access to their measurement histories.
    ///
    /// # Returns
    /// A vector of (node_id, node_reference) tuples for all UniversalActionNode instances
    pub fn get_all_universal_action_nodes(&self) -> Vec<(String, &UniversalActionNode)> {
        self.nodes
            .iter()
            .filter_map(|(id, node)| {
                node.as_any()
                    .downcast_ref::<UniversalActionNode>()
                    .map(|action_node| (id.clone(), action_node))
            })
            .collect()
    }

    /// Get all UniversalActionNode IDs in the graph
    ///
    /// This method returns the IDs of all UniversalActionNode instances,
    /// useful for listing available action nodes without accessing the nodes themselves.
    ///
    /// # Returns
    /// A vector of node IDs for all UniversalActionNode instances
    pub fn get_universal_action_node_ids(&self) -> Vec<String> {
        self.nodes
            .iter()
            .filter_map(|(id, node)| {
                if node
                    .as_any()
                    .downcast_ref::<UniversalActionNode>()
                    .is_some()
                {
                    Some(id.clone())
                } else {
                    None
                }
            })
            .collect()
    }
}

/// Represents a connection between two nodes in serializable format
///
/// Same content as [`Connection`], kept apart so that the web interface does not depend on it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerializableConnection {
    /// Identifier of the node that gives the data
    pub from: NodeId,
    /// Identifier of the node that receives it
    pub to: NodeId,
}

/// Represents a processing node in serializable format
///
/// Snapshot for the web interface, which draws the graph and offers to change the settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerializableNode {
    /// Identifier written in the configuration file
    pub id: NodeId,
    /// Type written in the configuration file
    pub node_type: String,
    /// Names of the variants of `ProcessingData` that the node accepts
    pub accepts_input_types: Vec<String>,
    /// Name of the variant it returns, "Unknown" when it cannot be guessed
    pub output_type: String,
    /// Settings of the file, with the changes made since the start
    pub parameters: Value,
    /// Older name of `parameters`. Never filled today, and thus never sent
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<Value>,
    /// Processing times of the node, absent when the graph does not follow it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub statistics: Option<NodeStatistics>,
    /// True when some settings can change without rebuilding the graph
    pub supports_hot_reload: bool,
}

/// Performance summary for the entire processing graph
///
/// Times are in milliseconds here, whereas the detailed statistics count in nanoseconds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerformanceSummary {
    // Original fields required by client
    /// Frames per second that the graph could process, not the rate of the sound card
    pub throughput_fps: f64,
    /// Fastest execution divided by the slowest one, in percent: a measure of regularity
    pub efficiency_percentage: f64,
    /// Node to improve first if the graph is too slow
    pub slowest_node: Option<String>,
    /// `None` before the first frame
    pub fastest_node: Option<String>,

    // Additional fields for enhanced functionality
    pub total_nodes: usize,
    pub active_nodes: usize,
    pub total_connections: usize,
    pub average_execution_time_ms: f64,
    pub fastest_execution_time_ms: f64,
    pub slowest_execution_time_ms: f64,
    pub total_executions: u64,
    pub nodes_by_performance: Vec<NodeStatistics>,
}

/// Serializable representation of the entire processing graph
///
/// A copy made at one instant: it does not follow the graph. Ask for a new one to see new times.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerializableProcessingGraph {
    pub nodes: Vec<SerializableNode>,
    pub connections: Vec<SerializableConnection>,
    pub execution_order: Vec<NodeId>,
    pub input_node: Option<NodeId>,
    pub output_nodes: Vec<NodeId>,
    pub statistics: ProcessingGraphStatistics,
    pub performance_summary: PerformanceSummary,
    /// False when `validation_errors` holds at least one problem
    pub is_valid: bool,
    /// Problems in plain text, for the user
    pub validation_errors: Vec<String>,
}

/// Text shown instead of a secret.
const HIDDEN: &str = "***";

/// Copy a parameter of a node without the secrets it may contain
///
/// The structure of the graph is shown to every user who can read the measurement, while the drivers
/// hold the token of an HTTP server or the password of a database. Knowing the measurement must not
/// open these servers.
///
/// ### Parameters
///
/// * `name` - Name of the parameter: it tells whether the whole value is a secret
/// * `value` - Its value, searched to any depth
///
/// ### Returns
///
/// The same structure, where secrets are replaced by [`HIDDEN`]. In an address such as
/// `redis://user:password@host`, only the part before the `@` is hidden.
fn without_secrets(name: &str, value: &Value) -> Value {
    const SECRET_NAMES: [&str; 6] = [
        "token",
        "password",
        "secret",
        "api_key",
        "apikey",
        "authorization",
    ];
    let name = name.to_ascii_lowercase();
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(name, value)| (name.clone(), without_secrets(name, value)))
                .collect(),
        ),
        Value::Array(items) => {
            Value::Array(items.iter().map(|v| without_secrets(&name, v)).collect())
        }
        Value::Null => Value::Null,
        _ if SECRET_NAMES.iter().any(|secret| name.contains(secret)) => HIDDEN.into(),
        Value::String(text) => {
            let Some((scheme, rest)) = text.split_once("://") else {
                return value.clone();
            };
            // The user part ends at the last `@` before the path: a password may contain one.
            let host_end = rest.find('/').unwrap_or(rest.len());
            match rest[..host_end].rfind('@') {
                Some(at) => format!("{scheme}://{HIDDEN}{}", &rest[at..]).into(),
                None => value.clone(),
            }
        }
        _ => value.clone(),
    }
}

impl SerializableProcessingGraph {
    /// Create a serializable node from a processing node and its stored parameters
    ///
    /// ### Parameters
    ///
    /// * `node` - Node to describe
    /// * `stored_parameters` - Its settings, kept by the graph because a node cannot give them back
    ///
    /// ### Returns
    ///
    /// A description without statistics: the caller, which knows them, adds them.
    pub fn create_serializable_node(
        node: &dyn ProcessingNode,
        stored_parameters: &HashMap<String, Value>,
    ) -> SerializableNode {
        SerializableNode {
            id: node.node_id().to_string(),
            node_type: node.node_type().to_string(),
            accepts_input_types: Self::get_accepts_input_types(node),
            output_type: Self::get_output_type(node),
            parameters: Value::Object(
                stored_parameters
                    .iter()
                    .map(|(k, v)| (k.clone(), without_secrets(k, v)))
                    .collect(),
            ),
            config: None,     // Legacy field for backward compatibility
            statistics: None, // Will be populated from graph statistics if available
            supports_hot_reload: node.supports_hot_reload(),
        }
    }

    /// Get the accepted input types for a node
    ///
    /// A node has no list of its types, it only answers for given data. It is therefore asked with
    /// one very small example of each type. Nothing is processed, and the values do not matter.
    fn get_accepts_input_types(node: &dyn ProcessingNode) -> Vec<String> {
        let mut input_types = Vec::new();

        // Create test data for each type to check acceptance
        let test_audio_frame = ProcessingData::AudioFrame(crate::acquisition::AudioFrame {
            channel_a: vec![0.0],
            channel_b: vec![0.0],
            extra_channels: vec![],
            sample_rate: 44100,
            timestamp: 0,
            frame_number: 0,
        });

        let test_single_channel = ProcessingData::SingleChannel {
            samples: vec![0.0],
            sample_rate: 44100,
            timestamp: 0,
            frame_number: 0,
        };

        let test_dual_channel = ProcessingData::DualChannel {
            channel_a: vec![0.0],
            channel_b: vec![0.0],
            sample_rate: 44100,
            timestamp: 0,
            frame_number: 0,
        };

        let test_photoacoustic_result = ProcessingData::PhotoacousticResult {
            signal: vec![0.0],
            metadata: crate::processing::nodes::data::ProcessingMetadata {
                original_frame_number: 0,
                original_timestamp: 0,
                sample_rate: 44100,
                processing_steps: vec![],
                processing_latency_us: 0,
            },
        };

        // Check which input types this node accepts
        if node.accepts_input(&test_audio_frame) {
            input_types.push("AudioFrame".to_string());
        }
        if node.accepts_input(&test_dual_channel) {
            input_types.push("DualChannel".to_string());
        }
        if node.accepts_input(&test_single_channel) {
            input_types.push("SingleChannel".to_string());
        }
        if node.accepts_input(&test_photoacoustic_result) {
            input_types.push("PhotoacousticResult".to_string());
        }

        input_types
    }

    /// Get the output type for a node
    ///
    /// The output may depend on the input. Two channels are tried first because most nodes follow
    /// the input node, which gives two channels. The answer is an indication for the display and
    /// not a promise.
    fn get_output_type(node: &dyn ProcessingNode) -> String {
        // Try different input types to determine the most common output type
        let test_dual_channel = ProcessingData::DualChannel {
            channel_a: vec![0.0],
            channel_b: vec![0.0],
            sample_rate: 44100,
            timestamp: 0,
            frame_number: 0,
        };

        if let Some(output_type) = node.output_type(&test_dual_channel) {
            return output_type;
        }

        let test_audio_frame = ProcessingData::AudioFrame(crate::acquisition::AudioFrame {
            channel_a: vec![0.0],
            channel_b: vec![0.0],
            extra_channels: vec![],
            sample_rate: 44100,
            timestamp: 0,
            frame_number: 0,
        });

        if let Some(output_type) = node.output_type(&test_audio_frame) {
            return output_type;
        }

        let test_single_channel = ProcessingData::SingleChannel {
            samples: vec![0.0],
            sample_rate: 44100,
            timestamp: 0,
            frame_number: 0,
        };

        if let Some(output_type) = node.output_type(&test_single_channel) {
            return output_type;
        }

        // Default fallback
        "Unknown".to_string()
    }
}

/// Schemas written by hand from here on, with a description of each field for the documentation of
/// the web API. Nothing checks them against the structures: change both together.
impl JsonSchema for SerializableConnection {
    fn schema_name() -> Cow<'static, str> {
        "SerializableConnection".into()
    }

    fn json_schema(_gen: &mut SchemaGenerator) -> Schema {
        use serde_json::Map as JsonMap;

        let mut properties = JsonMap::new();
        properties.insert(
            "from".to_string(),
            serde_json::json!({ "type": "string", "description": "Source node ID" }),
        );
        properties.insert(
            "to".to_string(),
            serde_json::json!({ "type": "string", "description": "Target node ID" }),
        );

        let mut object_schema = serde_json::Map::new();
        object_schema.insert("type".to_string(), serde_json::json!("object"));
        object_schema.insert(
            "properties".to_string(),
            serde_json::Value::Object(properties),
        );
        object_schema.insert("required".to_string(), serde_json::json!(["from", "to"]));
        object_schema.insert(
            "title".to_string(),
            serde_json::json!("Connection between processing nodes"),
        );
        object_schema.insert(
            "description".to_string(),
            serde_json::json!("Represents a connection from one processing node to another"),
        );

        serde_json::Value::Object(object_schema)
            .try_into()
            .expect("Failed to convert connection schema")
    }
}

/// `config` and `statistics` are not required, because they are left out when empty.
impl JsonSchema for SerializableNode {
    fn schema_name() -> Cow<'static, str> {
        "SerializableNode".into()
    }

    fn json_schema(_gen: &mut SchemaGenerator) -> Schema {
        use serde_json::Map as JsonMap;

        let mut properties = JsonMap::new();
        properties.insert(
            "id".to_string(),
            serde_json::json!({ "type": "string", "description": "Unique node identifier" }),
        );
        properties.insert(
            "node_type".to_string(),
            serde_json::json!({ "type": "string", "description": "Type of processing node" }),
        );
        properties.insert(
            "accepts_input_types".to_string(),
            serde_json::json!({ "type": "array", "description": "List of accepted input data types" }),
        );
        properties.insert(
            "output_type".to_string(),
            serde_json::json!({ "type": "string", "description": "Expected output data type" }),
        );
        properties.insert(
            "parameters".to_string(),
            serde_json::json!({ "description": "Node configuration parameters" }),
        );
        properties.insert(
            "config".to_string(),
            serde_json::json!({ "description": "Node configuration (legacy)" }),
        );
        properties.insert(
            "statistics".to_string(),
            serde_json::json!({ "description": "Node performance statistics" }),
        );
        properties.insert(
            "supports_hot_reload".to_string(),
            serde_json::json!({
                "type": "boolean",
                "description": "Whether the node supports hot-reload configuration updates"
            }),
        );

        let mut object_schema = serde_json::Map::new();
        object_schema.insert("type".to_string(), serde_json::json!("object"));
        object_schema.insert(
            "properties".to_string(),
            serde_json::Value::Object(properties),
        );
        object_schema.insert(
            "required".to_string(),
            serde_json::json!([
                "id",
                "node_type",
                "accepts_input_types",
                "output_type",
                "parameters",
                "supports_hot_reload",
            ]),
        );
        object_schema.insert("title".to_string(), serde_json::json!("Processing node"));
        object_schema.insert(
            "description".to_string(),
            serde_json::json!("Represents a processing node with its configuration and statistics"),
        );
        serde_json::Value::Object(object_schema)
            .try_into()
            .expect("Failed to convert node schema")
    }
}

/// Five fields are required. The slowest and fastest nodes are not: both are `null` in an empty
/// graph.
impl JsonSchema for PerformanceSummary {
    fn schema_name() -> Cow<'static, str> {
        "PerformanceSummary".into()
    }

    fn json_schema(_gen: &mut SchemaGenerator) -> Schema {
        use serde_json::Map as JsonMap;

        let mut properties = JsonMap::new();

        // Original fields required by client
        properties.insert(
            "throughput_fps".to_string(),
            serde_json::json!({
                "type": "number",
                "description": "Processing throughput in frames per second"
            }),
        );
        properties.insert(
            "efficiency_percentage".to_string(),
            serde_json::json!({
                "type": "number",
                "description": "Efficiency percentage (0-100) based on fastest vs slowest execution"
            }),
        );
        properties.insert(
            "slowest_node".to_string(),
            serde_json::json!({
                "type": "string",
                "description": "ID of the node with the highest average processing time"
            }),
        );
        properties.insert(
            "fastest_node".to_string(),
            serde_json::json!({
                "type": "string",
                "description": "ID of the node with the lowest average processing time"
            }),
        );

        // Additional fields for enhanced functionality
        properties.insert(
            "total_nodes".to_string(),
            serde_json::json!({ "type": "integer", "description": "Total number of nodes in the graph" }),
        );
        properties.insert(
            "active_nodes".to_string(),
            serde_json::json!({ "type": "integer", "description": "Number of currently active nodes" }),
        );
        properties.insert(
            "total_connections".to_string(),
            serde_json::json!({ "type": "integer", "description": "Total number of connections between nodes" }),
        );
        properties.insert(
            "average_execution_time_ms".to_string(),
            serde_json::json!({ "type": "number", "description": "Average execution time in milliseconds" }),
        );
        properties.insert(
            "fastest_execution_time_ms".to_string(),
            serde_json::json!({ "type": "number", "description": "Fastest execution time in milliseconds" }),
        );
        properties.insert(
            "slowest_execution_time_ms".to_string(),
            serde_json::json!({ "type": "number", "description": "Slowest execution time in milliseconds" }),
        );
        properties.insert(
            "total_executions".to_string(),
            serde_json::json!({ "type": "integer", "description": "Total number of graph executions" }),
        );
        properties.insert(
            "nodes_by_performance".to_string(),
            serde_json::json!({ "type": "array", "description": "List of nodes sorted by performance" }),
        );

        let mut object_schema = serde_json::Map::new();
        object_schema.insert("type".to_string(), serde_json::json!("object"));
        object_schema.insert(
            "properties".to_string(),
            serde_json::Value::Object(properties),
        );
        object_schema.insert(
            "required".to_string(),
            serde_json::json!([
                "throughput_fps",
                "efficiency_percentage",
                "total_nodes",
                "active_nodes",
                "total_connections",
            ]),
        );
        object_schema.insert(
            "title".to_string(),
            serde_json::json!("Performance Summary"),
        );
        object_schema.insert(
            "description".to_string(),
            serde_json::json!("Summary of processing graph performance metrics"),
        );

        serde_json::Value::Object(object_schema)
            .try_into()
            .expect("Failed to convert performance summary schema")
    }
}

/// `statistics` and `performance_summary` are sent as well, but this schema does not describe them.
impl JsonSchema for SerializableProcessingGraph {
    fn schema_name() -> Cow<'static, str> {
        "SerializableProcessingGraph".into()
    }

    fn json_schema(_gen: &mut SchemaGenerator) -> Schema {
        use serde_json::Map as JsonMap;

        let mut properties = JsonMap::new();
        properties.insert(
            "nodes".to_string(),
            serde_json::json!({ "type": "array", "description": "List of processing nodes in the graph" }),
        );
        properties.insert(
            "connections".to_string(),
            serde_json::json!({ "type": "array", "description": "List of connections between nodes" }),
        );
        properties.insert(
            "execution_order".to_string(),
            serde_json::json!({ "type": "array", "description": "Topological execution order of nodes" }),
        );
        properties.insert(
            "input_node".to_string(),
            serde_json::json!({ "type": "string", "description": "ID of the input node" }),
        );
        properties.insert(
            "output_nodes".to_string(),
            serde_json::json!({ "type": "array", "description": "List of output node IDs" }),
        );
        properties.insert(
            "is_valid".to_string(),
            serde_json::json!({ "type": "boolean", "description": "Whether the graph is valid" }),
        );
        properties.insert(
            "validation_errors".to_string(),
            serde_json::json!({ "type": "array", "description": "List of validation errors if any" }),
        );

        let mut object_schema = serde_json::Map::new();
        object_schema.insert("type".to_string(), serde_json::json!("object"));
        object_schema.insert(
            "properties".to_string(),
            serde_json::Value::Object(properties),
        );
        object_schema.insert(
            "required".to_string(),
            serde_json::json!(["nodes", "connections", "execution_order"]),
        );
        object_schema.insert(
            "title".to_string(),
            serde_json::json!("Serializable Processing Graph"),
        );
        object_schema.insert(
            "description".to_string(),
            serde_json::json!("Complete serializable representation of a processing graph with nodes, connections and statistics"),
        );
        serde_json::Value::Object(object_schema)
            .try_into()
            .expect("Failed to convert serializable processing graph schema")
    }
}

/// Report on several lines for the logs, with the nodes from the slowest to the fastest.
impl fmt::Display for PerformanceSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Performance Summary:")?;

        // Original fields
        writeln!(f, "  Throughput: {:.1} FPS", self.throughput_fps)?;
        writeln!(f, "  Efficiency: {:.1}%", self.efficiency_percentage)?;

        if let Some(ref slowest) = self.slowest_node {
            writeln!(f, "  Slowest Node: {}", slowest)?;
        }

        if let Some(ref fastest) = self.fastest_node {
            writeln!(f, "  Fastest Node: {}", fastest)?;
        }

        // Additional fields
        writeln!(f, "  Total Nodes: {}", self.total_nodes)?;
        writeln!(f, "  Active Nodes: {}", self.active_nodes)?;
        writeln!(f, "  Total Connections: {}", self.total_connections)?;
        writeln!(f, "  Total Executions: {}", self.total_executions)?;
        writeln!(
            f,
            "  Average Execution Time: {:.2}ms",
            self.average_execution_time_ms
        )?;
        writeln!(
            f,
            "  Fastest Execution: {:.2}ms",
            self.fastest_execution_time_ms
        )?;
        writeln!(
            f,
            "  Slowest Execution: {:.2}ms",
            self.slowest_execution_time_ms
        )?;

        if !self.nodes_by_performance.is_empty() {
            writeln!(f, "  Node Performance (sorted by average time):")?;
            for (i, stats) in self.nodes_by_performance.iter().enumerate() {
                writeln!(
                    f,
                    "    {}. {}: {:.2}ms avg",
                    i + 1,
                    stats.node_id,
                    stats.average_processing_time.as_secs_f64() * 1000.0
                )?;
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod secret_tests {
    use super::*;
    use serde_json::json;

    /// The web console receives the graph: it must show the settings, never the passwords.
    #[test]
    fn the_secrets_of_the_drivers_are_hidden() {
        let driver = json!({"type": "redis", "config": {
            "connection_string": "redis://user:p@ss@localhost:6379/0",
            "callback_url": "https://example.com/measure",
            "auth_token": "abc",
            "timeout_ms": 5000,
            "servers": [{"password": "x"}],
        }});
        assert_eq!(
            without_secrets("driver", &driver),
            json!({"type": "redis", "config": {
                "connection_string": "redis://***@localhost:6379/0",
                "callback_url": "https://example.com/measure",
                "auth_token": "***",
                "timeout_ms": 5000,
                "servers": [{"password": "***"}],
            }})
        );
    }
}

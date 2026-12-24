// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project
// and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! System health and statistics API endpoint
//!
//! This module provides protected endpoints for system monitoring including
//! CPU usage, memory consumption, thread count, and combined system health metrics.

use log::info;
use rocket::http::Status;
use rocket::serde::json::Json;
use rocket::{get, response::status, State};
use rocket_okapi::okapi::openapi3::OpenApi;
use rocket_okapi::openapi_get_routes_spec;
use rocket_okapi::JsonSchema;

use crate::processing::computing_nodes::{
    is_recent, ComputingSharedData, MeasurementStatus, MAX_RESULT_AGE,
};
use crate::processing::SerializableProcessingGraph;
use crate::utility::system_stats::SystemStats;
use crate::visualization::shared_state::SharedVisualizationState;
use auth_macros::openapi_protect_get;
use serde::{Deserialize, Serialize};

/// Combined system and processing health report
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SystemHealthReport {
    /// Current system resource statistics
    pub system_stats: SystemStats,
    /// Processing pipeline performance summary
    pub processing_summary: Option<ProcessingPerformanceSummary>,
    /// Overall system health assessment
    pub health_status: HealthStatus,
    /// Recommendations for system optimization
    pub recommendations: Vec<String>,
}

/// Processing performance summary for health monitoring
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProcessingPerformanceSummary {
    /// Average processing time per frame in milliseconds
    pub avg_execution_time_ms: f64,
    /// Processing efficiency percentage (0-100)
    pub efficiency_percentage: f64,
    /// Number of active processing nodes
    pub active_nodes: usize,
    /// Total number of completed executions
    pub total_executions: u64,
    /// ID of the slowest node (bottleneck)
    pub slowest_node: Option<String>,
}

/// System health status assessment
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub enum HealthStatus {
    /// All systems operating normally
    Healthy,
    /// Minor performance issues detected
    Warning { issues: Vec<String> },
    /// Significant performance degradation
    Critical { issues: Vec<String> },
}

/// Get current system statistics
///
/// **Endpoint:** `GET /api/system/stats`
///
/// Returns current system resource usage including:
/// - CPU usage percentage
/// - Memory consumption (physical and virtual)
/// - Thread count
/// - System uptime information
///
/// ### Authentication
///
/// This endpoint requires a valid JWT bearer token in the Authorization header.
///
/// ### Returns
///
/// Returns JSON response containing `SystemStats` with current system metrics.
///
/// ### Example Response
///
/// ```json
/// {
///   "cpu_usage_percent": 25.4,
///   "memory_usage_mb": 512,
///   "virtual_memory_mb": 1024,
///   "thread_count": 8,
///   "total_cpu_cores": 4,
///   "available_memory_mb": 3584,
///   "uptime_seconds": 86400,
///   "process_uptime_seconds": 3600,
///   "timestamp": 1640995200
/// }
/// ```
#[openapi_protect_get("/api/system/stats", "read:api", tag = "System")]
pub async fn get_system_stats() -> Result<Json<SystemStats>, Status> {
    info!("Fetching current system statistics");

    match SystemStats::current() {
        Ok(stats) => {
            info!(
                "System stats collected successfully: {}",
                stats.format_for_logging()
            );
            Ok(Json(stats))
        }
        Err(e) => {
            let error_msg = format!("Failed to collect system statistics: {}", e);
            log::error!("{}", error_msg);
            Err(Status::InternalServerError)
        }
    }
}

/// Get comprehensive system health report
///
/// **Endpoint:** `GET /api/system/health`
///
/// Returns a comprehensive health assessment combining:
/// - System resource statistics
/// - Processing pipeline performance
/// - Health status evaluation
/// - Optimization recommendations
///
/// ### Authentication
///
/// This endpoint requires a valid JWT bearer token in the Authorization header.
///
/// ### Returns
///
/// Returns JSON response containing `SystemHealthReport` with complete system assessment.
///
/// ### Health Status Levels
///
/// - **Healthy**: All systems operating within normal parameters
/// - **Warning**: Minor performance issues detected but system functional
/// - **Critical**: No usable measurement, a part of the program has stopped, or the processor is
///   overloaded
///
/// ### Example Response
///
/// ```json
/// {
///   "system_stats": { /* SystemStats object */ },
///   "processing_summary": {
///     "avg_execution_time_ms": 5.2,
///     "efficiency_percentage": 98.5,
///     "active_nodes": 4,
///     "total_executions": 15420,
///     "slowest_node": "bandpass_filter"
///   },
///   "health_status": {
///     "Healthy": null
///   },
///   "recommendations": [
///     "System operating optimally"
///   ]
/// }
/// ```
#[openapi_protect_get("/api/system/health", "read:api", tag = "System")]
pub async fn get_system_health(
    shared_state: &State<SharedVisualizationState>,
) -> Result<Json<SystemHealthReport>, Status> {
    info!("Generating comprehensive system health report");

    build_health_report(shared_state).await
}

/// Gather the state of the computer, of the program and of the measurement
///
/// Apart from the route: its macro changes the returned type, which forbids `?` there.
///
/// ### Errors
///
/// `InternalServerError` when the system refuses to give its statistics
async fn build_health_report(
    shared_state: &SharedVisualizationState,
) -> Result<Json<SystemHealthReport>, Status> {
    let system_stats = SystemStats::current().map_err(|e| {
        log::error!("Failed to collect system statistics: {e}");
        Status::InternalServerError
    })?;
    let processing_summary = if shared_state.has_processing_statistics().await {
        shared_state
            .get_processing_graph()
            .await
            .map(|graph| create_processing_summary(&graph))
    } else {
        None
    };

    let mut problems = shared_state.faults().await;
    // Copied, not held: the measurement writes into it at each frame.
    let measurement = match shared_state.computing_state().await {
        Some(state) => Some(state.read().await.clone()),
        None => None,
    };
    if let Some(measurement) = measurement {
        problems.extend(measurement_problem(
            &measurement,
            system_stats.process_uptime_seconds,
        ));
    }
    let (health_status, recommendations) =
        assess_system_health(&system_stats, &processing_summary, &problems);

    info!("System health report generated successfully");
    Ok(Json(SystemHealthReport {
        system_stats,
        processing_summary,
        health_status,
        recommendations,
    }))
}

/// The analyzer works, but has nothing to show for the moment.
fn is_waiting(status: MeasurementStatus) -> bool {
    matches!(
        status,
        MeasurementStatus::NoPeak | MeasurementStatus::SignalTooLow | MeasurementStatus::Averaging
    )
}

/// Tell why the analyzer gives no measurement
///
/// The processor may be idle precisely because nothing is measured any more, so the load of the
/// computer says nothing about the instrument.
///
/// ### Parameters
///
/// * `state` - Results of the processing graph
/// * `uptime` - Seconds since the start of the program
///
/// ### Returns
///
/// `None` when a node has given a usable and recent result, when the signal is only too weak, or
/// while the program is starting
fn measurement_problem(state: &ComputingSharedData, uptime: u64) -> Option<String> {
    let results = || state.peak_results.values();
    if results().any(|r| r.status.is_usable() && is_recent(r.timestamp)) {
        return None;
    }
    if uptime <= MAX_RESULT_AGE.as_secs() {
        return None;
    }
    // Three normal situations: clean air gives no line to a peak finder, or a weak one, and a
    // lock-in averages for a while before its first value. Their status is given with the result itself.
    if results().any(|r| is_recent(r.timestamp) && is_waiting(r.status)) {
        return None;
    }
    let Some(latest) = results().max_by_key(|r| r.timestamp) else {
        return Some("No measurement since the start".to_string());
    };
    if is_recent(latest.timestamp) {
        return Some(format!("No usable measurement: {}", latest.status));
    }
    let age = latest.timestamp.elapsed().unwrap_or_default().as_secs();
    Some(format!("No measurement for {age} seconds"))
}

/// Create processing performance summary from graph statistics
fn create_processing_summary(graph: &SerializableProcessingGraph) -> ProcessingPerformanceSummary {
    let performance_summary = &graph.performance_summary;

    ProcessingPerformanceSummary {
        avg_execution_time_ms: performance_summary.average_execution_time_ms,
        efficiency_percentage: performance_summary.efficiency_percentage,
        active_nodes: performance_summary.active_nodes,
        total_executions: performance_summary.total_executions,
        slowest_node: performance_summary.slowest_node.clone(),
    }
}

/// Assess overall system health and generate recommendations
fn assess_system_health(
    system_stats: &SystemStats,
    processing_summary: &Option<ProcessingPerformanceSummary>,
    problems: &[String],
) -> (HealthStatus, Vec<String>) {
    // Whatever stops the measurement is critical, even on a computer in perfect health.
    let mut issues = problems.to_vec();
    let mut recommendations = Vec::new();
    if !problems.is_empty() {
        recommendations.push(
            "Check the sound card, the laser and the log, then restart the program".to_string(),
        );
    }

    // CPU usage assessment
    if system_stats.cpu_usage_percent > 90.0 {
        issues.push("Extremely high CPU usage detected".to_string());
        recommendations
            .push("Consider reducing processing load or optimizing algorithms".to_string());
    } else if system_stats.cpu_usage_percent > 70.0 {
        issues.push("High CPU usage detected".to_string());
        recommendations
            .push("Monitor CPU usage and consider optimization if sustained".to_string());
    }

    // Memory usage assessment
    let memory_usage_percent = system_stats.memory_usage_percent();
    if memory_usage_percent > 85.0 {
        issues.push(format!("High memory usage: {:.1}%", memory_usage_percent));
        recommendations
            .push("Consider increasing available memory or optimizing memory usage".to_string());
    } else if memory_usage_percent > 70.0 {
        issues.push(format!(
            "Elevated memory usage: {:.1}%",
            memory_usage_percent
        ));
        recommendations.push("Monitor memory usage trends".to_string());
    }

    // Thread count assessment
    // Sleeping threads cost nothing, and this program has dozens of them. Hundreds mean that some
    // are created and never end.
    if system_stats.thread_count.is_some_and(|count| count > 300) {
        issues.push("Abnormally high number of threads".to_string());
        recommendations.push("Restart the program and report the problem".to_string());
    }

    // Processing pipeline assessment
    if let Some(processing) = processing_summary {
        if processing.efficiency_percentage < 80.0 {
            issues.push(format!(
                "Low processing efficiency: {:.1}%",
                processing.efficiency_percentage
            ));
            recommendations
                .push("Investigate processing bottlenecks and optimize pipeline".to_string());
        }

        if processing.avg_execution_time_ms > 50.0 {
            issues.push("High average processing time detected".to_string());
            recommendations
                .push("Profile processing nodes to identify performance bottlenecks".to_string());
        }

        if let Some(ref slowest_node) = processing.slowest_node {
            recommendations.push(format!(
                "Consider optimizing node '{}' which shows the highest processing time",
                slowest_node
            ));
        }
    }

    // Determine overall health status
    let health_status = if !problems.is_empty() || system_stats.cpu_usage_percent > 90.0 {
        HealthStatus::Critical {
            issues: issues.clone(),
        }
    } else if !issues.is_empty() {
        HealthStatus::Warning {
            issues: issues.clone(),
        }
    } else {
        recommendations.push("System operating optimally".to_string());
        HealthStatus::Healthy
    };

    (health_status, recommendations)
}

/// Get system API routes and OpenAPI specification
///
/// This function returns the Rocket routes and OpenAPI specification for
/// system health and statistics endpoints, ready for mounting in the server.
///
/// ### Returns
///
/// A tuple containing:
/// * Vector of Rocket routes for system endpoints
/// * OpenAPI specification for documentation
pub fn get_system_routes() -> (Vec<rocket::Route>, OpenApi) {
    openapi_get_routes_spec![get_system_stats, get_system_health]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processing::computing_nodes::PeakResult;

    #[test]
    fn test_health_assessment_healthy() {
        let stats = SystemStats {
            cpu_usage_percent: 25.0,
            memory_usage_mb: 512,
            virtual_memory_mb: 1024,
            thread_count: Some(4),
            total_cpu_cores: 4,
            available_memory_mb: 3584,
            uptime_seconds: 86400,
            process_uptime_seconds: 3600,
            timestamp: 1640995200,
        };

        let processing = Some(ProcessingPerformanceSummary {
            avg_execution_time_ms: 5.0,
            efficiency_percentage: 95.0,
            active_nodes: 4,
            total_executions: 1000,
            slowest_node: Some("filter".to_string()),
        });

        let (health_status, recommendations) = assess_system_health(&stats, &processing, &[]);

        assert!(matches!(health_status, HealthStatus::Healthy));
        assert!(recommendations.iter().any(|r| r.contains("optimally")));
    }

    #[test]
    fn test_health_assessment_warning() {
        let stats = SystemStats {
            cpu_usage_percent: 75.0, // High CPU
            memory_usage_mb: 2048,
            virtual_memory_mb: 4096,
            thread_count: Some(8),
            total_cpu_cores: 4,
            available_memory_mb: 2048,
            uptime_seconds: 86400,
            process_uptime_seconds: 3600,
            timestamp: 1640995200,
        };

        let (health_status, _) = assess_system_health(&stats, &None, &[]);

        assert!(matches!(health_status, HealthStatus::Warning { .. }));
    }

    #[test]
    fn test_health_assessment_critical() {
        let stats = SystemStats {
            cpu_usage_percent: 95.0, // Extremely high CPU
            memory_usage_mb: 4096,
            virtual_memory_mb: 8192,
            thread_count: Some(400),
            total_cpu_cores: 4,
            available_memory_mb: 512,
            uptime_seconds: 86400,
            process_uptime_seconds: 3600,
            timestamp: 1640995200,
        };

        let (health_status, _) = assess_system_health(&stats, &None, &[]);

        assert!(matches!(health_status, HealthStatus::Critical { .. }));
    }

    /// The computer is idle, but nothing is measured: this used to be reported as healthy.
    #[test]
    fn an_analyzer_without_measurement_is_not_healthy() {
        let result = |status, age| {
            let mut state = ComputingSharedData::default();
            let at = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
            state.update_peak_result("peak".to_string(), PeakResult::without_value(status, at));
            state
        };
        let nothing = ComputingSharedData::default();
        assert_eq!(measurement_problem(&nothing, 5), None, "still starting");
        assert!(measurement_problem(&nothing, 100)
            .unwrap()
            .contains("since the start"));

        let silent = result(MeasurementStatus::SilentInput, 0);
        assert!(measurement_problem(&silent, 100)
            .unwrap()
            .contains("usable"));
        let clean_air = result(MeasurementStatus::NoPeak, 0);
        assert_eq!(measurement_problem(&clean_air, 100), None);
        let old = result(MeasurementStatus::Valid, 100);
        assert!(measurement_problem(&old, 1000)
            .unwrap()
            .contains("100 seconds"));
        let good = result(MeasurementStatus::Valid, 1);
        assert_eq!(measurement_problem(&good, 1000), None);

        let stats = SystemStats {
            cpu_usage_percent: 1.0,
            memory_usage_mb: 100,
            virtual_memory_mb: 100,
            thread_count: Some(4),
            total_cpu_cores: 4,
            available_memory_mb: 4000,
            uptime_seconds: 100,
            process_uptime_seconds: 100,
            timestamp: 0,
        };
        let (status, _) = assess_system_health(&stats, &None, &["No measurement".to_string()]);
        assert!(matches!(status, HealthStatus::Critical { .. }));
    }
}

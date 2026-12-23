// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! routes for computing nodes
use crate::processing::computing_nodes::{
    amplitude_to_db, MeasurementStatus, PeakResult, SharedComputingState,
};
use auth_macros::openapi_protect_get;
use rocket::serde::json::Json;
use rocket::serde::{Deserialize, Serialize};
use rocket::{get, response::status, State};
use rocket_okapi::okapi::openapi3::OpenApi;
use rocket_okapi::openapi_get_routes_spec;
use rocket_okapi::JsonSchema;
use std::collections::HashMap;
use std::time::SystemTime;

/// Result of one peak finder, as seen by the web clients
///
/// Without a measurement the values are `null` and `status` gives the reason: a client must never
/// show the previous value.
#[derive(Serialize, Deserialize, Debug, Clone, JsonSchema)]
pub struct PeakResultResponse {
    /// Frequency of the peak in Hz
    pub frequency: Option<f32>,
    /// Linear amplitude (1.0 = full scale)
    pub amplitude: Option<f32>,
    /// Same amplitude in dB for display, 60 dB being full scale
    pub amplitude_db: Option<f32>,
    /// Concentration in ppm, `null` too when no concentration node uses this peak
    pub concentration_ppm: Option<f32>,
    /// Whether the values can be used, and otherwise why
    pub status: MeasurementStatus,
    /// Instant at which the sound was recorded
    pub timestamp: SystemTime,
    /// Details given by some nodes, as text. A lock-in gives `phase_degrees`, `noise_amplitude`,
    /// `harmonic` and `averaged_frames`
    #[serde(default)]
    pub details: HashMap<String, String>,
}

impl From<&PeakResult> for PeakResultResponse {
    fn from(result: &PeakResult) -> Self {
        // JSON has no NaN: a missing value is explicit here
        let known = |value: f32| value.is_finite().then_some(value);
        Self {
            frequency: known(result.frequency),
            amplitude: known(result.amplitude),
            amplitude_db: known(amplitude_to_db(result.amplitude)),
            concentration_ppm: result.concentration_ppm.and_then(known),
            status: result.status,
            timestamp: result.timestamp,
            details: result.processing_metadata.clone(),
        }
    }
}

/// State of every peak finder and lock-in of the processing graph
#[derive(Serialize, Deserialize, Debug, Clone, JsonSchema)]
pub struct ComputingResponse {
    /// Peak results from multiple nodes, keyed by node ID
    pub peak_results: HashMap<String, PeakResultResponse>,

    /// Legacy fields for backward compatibility, `null` without a usable measurement
    pub peak_frequency: Option<f32>,
    pub peak_amplitude: Option<f32>,
    pub concentration_ppm: Option<f32>,
    pub polynomial_coefficients: [f64; 5],

    /// Node IDs that have usable data (within last 30 seconds)
    pub active_node_ids: Vec<String>,

    /// Most recent result across all nodes
    pub latest_result: Option<PeakResultResponse>,
}

/// Computing API endpoint that returns live data from SharedComputingState
#[openapi_protect_get("/api/computing", "read:api", tag = "Computing")]
pub async fn computing_api(
    computing_state: &State<SharedComputingState>,
) -> Json<ComputingResponse> {
    // Read from the shared computing state
    let shared_data = computing_state.read().await;

    // Convert peak results to response format
    let peak_results: HashMap<String, PeakResultResponse> = shared_data
        .peak_results
        .iter()
        .map(|(node_id, result)| (node_id.clone(), result.into()))
        .collect();

    // Find the most recent result
    let latest_result = shared_data
        .get_latest_peak_result()
        .map(PeakResultResponse::from);

    // Get active node IDs (nodes with recent data)
    let active_node_ids: Vec<String> = shared_data
        .peak_results
        .keys()
        .filter(|node_id| shared_data.has_recent_peak_data(node_id))
        .cloned()
        .collect();

    let response = ComputingResponse {
        peak_results,
        // Legacy fields for backward compatibility
        peak_frequency: shared_data.peak_frequency,
        peak_amplitude: shared_data.peak_amplitude,
        concentration_ppm: shared_data.concentration_ppm,
        polynomial_coefficients: shared_data.polynomial_coefficients,
        active_node_ids,
        latest_result,
    };

    Json(response)
}

/// Centralized function to get all computing routes with OpenAPI documentation
pub fn get_computing_routes() -> (Vec<rocket::Route>, OpenApi) {
    openapi_get_routes_spec![computing_api]
}

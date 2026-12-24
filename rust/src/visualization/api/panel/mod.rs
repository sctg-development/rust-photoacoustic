// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Front panel API endpoints
//!
//! The data need the same permission as the other measurements. The files of the page are public:
//! they are the same in every instrument, and a browser loads a module without the token.

use rocket::http::{ContentType, Status};
use rocket::serde::json::Json;
use rocket::{get, response::status, State};
use rocket_okapi::okapi::openapi3::OpenApi;
use rocket_okapi::openapi_get_routes_spec;

use crate::visualization::api::get::config::ConfigState;
use crate::visualization::shared_state::SharedVisualizationState;
use auth_macros::openapi_protect_get;

/// Get the state of the instrument
///
/// **Endpoint:** `GET /api/panel`
///
/// Returns the channels with their value, alarm and condition (NAMUR NE 107), and the messages for
/// the operator, in English, French and Chinese. The format is the one of every analyzer of the
/// range; its field `schema` increases when it changes.
///
/// ### Authentication
///
/// This endpoint requires a valid JWT bearer token in the Authorization header.
#[openapi_protect_get("/api/panel", "read:api", tag = "Panel")]
pub async fn get_panel(
    shared_state: &State<SharedVisualizationState>,
    config: &ConfigState,
) -> Json<serde_json::Value> {
    // Copied, not held: the measurement writes into it at each frame.
    let measurement = match shared_state.computing_state().await {
        Some(state) => Some(state.read().await.clone()),
        None => None,
    };
    let faults = shared_state.faults().await;
    let settings = config.read().await.panel.clone();
    let monitor = shared_state.panel_monitor();
    let panel = monitor
        .read()
        .await
        .panel(&settings, measurement.as_ref(), &faults);
    // Only texts, booleans and finite numbers: the conversion cannot fail.
    Json(serde_json::to_value(panel).unwrap_or_default())
}

/// Get the trend of the last 24 hours
///
/// **Endpoint:** `GET /api/panel/history`
///
/// Returns the mean and the maximum of each minute for each channel, `null` without a value. The
/// trend is in memory only: a restart empties it.
///
/// ### Authentication
///
/// This endpoint requires a valid JWT bearer token in the Authorization header.
#[openapi_protect_get("/api/panel/history", "read:api", tag = "Panel")]
pub async fn get_panel_history(
    shared_state: &State<SharedVisualizationState>,
) -> Json<serde_json::Value> {
    let monitor = shared_state.panel_monitor();
    let history = monitor.read().await.history_json();
    Json(serde_json::from_str(&history).unwrap_or_default())
}

/// Files of the panel component, compiled into the program with the format of its data.
///
/// Outside the OpenAPI document, like the other static files.
///
/// ### Errors
///
/// `404` for a name out of the fixed list: nothing is read from the disk
#[get("/api/panel/assets/<name>")]
pub fn get_panel_asset(name: &str) -> Result<(ContentType, &'static str), Status> {
    let asset = analyzer_panel::assets::find(name).ok_or(Status::NotFound)?;
    let content_type =
        ContentType::parse_flexible(asset.content_type).unwrap_or(ContentType::Plain);
    Ok((content_type, asset.body))
}

/// Get panel API routes and OpenAPI specification
///
/// ### Returns
///
/// The protected routes with their OpenAPI specification. [`get_panel_asset`] is mounted apart.
pub fn get_panel_routes() -> (Vec<rocket::Route>, OpenApi) {
    openapi_get_routes_spec![get_panel, get_panel_history]
}

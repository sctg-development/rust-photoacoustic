// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! This module implements the ConcentrationNode, which calculates gas concentration from peak amplitude.
//!
//! The ConcentrationNode is a specialized ComputingNode that implements the ProcessingNode trait.
//! It performs concentration calculations based on peak amplitude data from PeakFinderNode instances
//! while passing the original data through unchanged. This enables real-time concentration calculation
//! for photoacoustic applications using configurable polynomial coefficients.
//!
//! # Features
//!
//! - **Multi-instance support**: Multiple ConcentrationNode instances can coexist
//! - **Selective source binding**: Each node can bind to a specific PeakFinderNode via `computing_peak_finder_id`
//! - **Individual polynomial coefficients**: Each node can have its own calibration polynomial
//! - **Pass-through processing**: Original signal data flows unchanged to next node
//! - **Shared state updates**: Concentration results are stored in global shared state
//! - **No value rather than a false one**: when the peak cannot be used, the result carries the
//!   reason and no concentration. The last value is never kept
//! - **Temperature compensation**: accepted in the configuration but not written yet. The node says
//!   so in the log and in its results
//! - **Multi-spectral analysis**: Support for different spectral lines/harmonics
//!
//! # Calibration
//!
//! The polynomial applies to the *linear* amplitude (1.0 = full scale), because the photoacoustic
//! signal is proportional to the concentration. Versions that applied it to decibels gave a value
//! that hardly depended on the gas: coefficients found with them must be measured again.
//!
//! # Configuration
//!
//! The ConcentrationNode configuration includes:
//! - `id`: Unique identifier for this node instance
//! - `computing_peak_finder_id`: ID of the PeakFinderNode to use as data source
//! - `polynomial_coefficients`: 5-element array for 4th-degree polynomial [a₀, a₁, a₂, a₃, a₄]
//! - `temperature_compensation`: Enable/disable temperature correction
//! - `spectral_line_id`: Optional identifier for the spectral line being analyzed
//!
//! # Usage
//!
//! ```rust
//! use rust_photoacoustic::processing::computing_nodes::concentration::ConcentrationNode;
//! use rust_photoacoustic::processing::{ProcessingNode, ProcessingData};
//!
//! let mut concentration_node = ConcentrationNode::new("concentration_calc".to_string())
//!     .with_peak_finder_source("primary_peak_finder".to_string())
//!     .with_polynomial_coefficients([0.0, 1000.0, 0.0, 0.0, 0.0]);
//! ```

use crate::processing::computing_nodes::{
    update_state, ComputingSharedData, ConcentrationResult, MeasurementStatus, PeakResult,
    SharedComputingState,
};
use crate::processing::nodes::ProcessingMetadata;
use crate::processing::{ProcessingData, ProcessingNode};
use anyhow::{anyhow, Result};
use log::{debug, info, warn};
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::RwLock;

/// A computing node that calculates gas concentration from peak amplitude data
///
/// This node implements concentration calculation using configurable polynomial coefficients.
/// It can be bound to a specific PeakFinderNode or operate in automatic mode using the most
/// recent peak data available. Multiple instances can coexist to analyze different spectral
/// lines or test different calibration polynomials.
pub struct ConcentrationNode {
    /// Unique identifier for this node
    id: String,

    /// ID of the PeakFinderNode to use as data source
    /// If None, uses the most recent peak data available
    computing_peak_finder_id: Option<String>,

    /// Polynomial coefficients for concentration calculation [a₀, a₁, a₂, a₃, a₄]
    /// Concentration(ppm) = a₀ + a₁*A + a₂*A² + a₃*A³ + a₄*A⁴
    /// where A is the linear peak amplitude (1.0 = full scale)
    polynomial_coefficients: [f64; 5],

    /// Temperature compensation requested by the configuration. It is not written yet: the value is
    /// kept only to warn the user
    temperature_compensation: bool,

    /// Optional identifier for the spectral line being analyzed
    spectral_line_id: Option<String>,

    /// Minimum amplitude threshold for valid concentration calculation
    min_amplitude_threshold: f32,

    /// Upper limit of the calibrated range. Above it the polynomial is an extrapolation
    max_concentration_ppm: f32,

    /// Shared state for communicating results to other nodes
    shared_state: Arc<RwLock<ComputingSharedData>>,

    /// Statistics for monitoring performance
    processing_count: u64,
    calculation_count: u64,
    last_calculation_time: Option<SystemTime>,
}

impl ConcentrationNode {
    /// Create a new ConcentrationNode with default parameters
    ///
    /// Default configuration:
    /// - No specific PeakFinderNode binding (uses most recent data)
    /// - Linear polynomial: [0.0, 1.0, 0.0, 0.0, 0.0] (amplitude = concentration)
    /// - Temperature compensation disabled
    /// - Minimum amplitude threshold: 0.001
    /// - Maximum concentration: 10000.0 ppm
    ///
    /// # Arguments
    ///
    /// * `id` - Unique identifier for this node
    ///
    /// # Returns
    ///
    /// A new ConcentrationNode instance with default configuration
    pub fn new(id: String) -> Self {
        Self {
            id,
            computing_peak_finder_id: None,
            polynomial_coefficients: [0.0, 1.0, 0.0, 0.0, 0.0], // Linear by default
            temperature_compensation: false,
            spectral_line_id: None,
            min_amplitude_threshold: 0.001,
            max_concentration_ppm: 10000.0,
            shared_state: Arc::new(RwLock::new(ComputingSharedData::default())),
            processing_count: 0,
            calculation_count: 0,
            last_calculation_time: None,
        }
    }

    /// Create a new ConcentrationNode with an external shared computing state
    ///
    /// This constructor allows sharing the computing state between multiple nodes,
    /// enabling centralized management of analytical results.
    ///
    /// # Arguments
    ///
    /// * `id` - Unique identifier for this node
    /// * `shared_state` - Optional shared computing state. If None, creates a new one.
    ///
    /// # Returns
    ///
    /// A new ConcentrationNode instance with the provided or new shared state
    pub fn new_with_shared_state(id: String, shared_state: Option<SharedComputingState>) -> Self {
        let shared_state =
            shared_state.unwrap_or_else(|| Arc::new(RwLock::new(ComputingSharedData::default())));

        Self {
            id,
            computing_peak_finder_id: None,
            polynomial_coefficients: [0.0, 1.0, 0.0, 0.0, 0.0],
            temperature_compensation: false,
            spectral_line_id: None,
            min_amplitude_threshold: 0.001,
            max_concentration_ppm: 10000.0,
            shared_state,
            processing_count: 0,
            calculation_count: 0,
            last_calculation_time: None,
        }
    }

    /// Set the PeakFinderNode ID to use as data source
    ///
    /// # Arguments
    ///
    /// * `peak_finder_id` - ID of the PeakFinderNode to bind to
    ///
    /// # Returns
    ///
    /// Self for method chaining
    pub fn with_peak_finder_source(mut self, peak_finder_id: String) -> Self {
        self.computing_peak_finder_id = Some(peak_finder_id);
        self
    }

    /// Set the polynomial coefficients for concentration calculation
    ///
    /// # Arguments
    ///
    /// * `coefficients` - Array of 5 coefficients [a₀, a₁, a₂, a₃, a₄]
    ///
    /// # Returns
    ///
    /// Self for method chaining
    pub fn with_polynomial_coefficients(mut self, coefficients: [f64; 5]) -> Self {
        self.polynomial_coefficients = coefficients;
        self
    }

    /// Request temperature compensation
    ///
    /// The correction does not exist yet: the node only logs a warning, and its results keep
    /// `temperature_compensated` at false.
    ///
    /// # Arguments
    ///
    /// * `enabled` - Whether to enable temperature compensation
    ///
    /// # Returns
    ///
    /// Self for method chaining
    pub fn with_temperature_compensation(mut self, enabled: bool) -> Self {
        self.set_temperature_compensation(enabled);
        self
    }

    /// Set the spectral line identifier
    ///
    /// # Arguments
    ///
    /// * `line_id` - Identifier for the spectral line being analyzed
    ///
    /// # Returns
    ///
    /// Self for method chaining
    pub fn with_spectral_line_id(mut self, line_id: String) -> Self {
        self.spectral_line_id = Some(line_id);
        self
    }

    /// Set the minimum amplitude threshold for calculations
    ///
    /// # Arguments
    ///
    /// * `threshold` - Minimum amplitude for valid concentration calculation
    ///
    /// # Returns
    ///
    /// Self for method chaining
    pub fn with_min_amplitude_threshold(mut self, threshold: f32) -> Self {
        self.min_amplitude_threshold = threshold.max(0.0);
        self
    }

    /// Set the maximum concentration limit
    ///
    /// # Arguments
    ///
    /// * `max_ppm` - Maximum concentration in ppm for safety/validation
    ///
    /// # Returns
    ///
    /// Self for method chaining
    pub fn with_max_concentration(mut self, max_ppm: f32) -> Self {
        self.max_concentration_ppm = max_ppm.max(0.0);
        self
    }

    /// Store the request for temperature compensation and warn that it has no effect
    fn set_temperature_compensation(&mut self, enabled: bool) {
        self.temperature_compensation = enabled;
        if enabled {
            warn!(
                "Concentration node '{}': temperature compensation is not available yet, \
                 concentrations are published without it",
                self.id
            );
        }
    }

    /// Get the shared computing state
    ///
    /// # Returns
    ///
    /// Reference to the shared computing state
    pub fn get_shared_state(&self) -> &SharedComputingState {
        &self.shared_state
    }

    /// Calculate concentration from a peak using the polynomial coefficients
    ///
    /// Uses the configured polynomial: C(ppm) = a₀ + a₁*A + a₂*A² + a₃*A³ + a₄*A⁴
    /// where A is the linear peak amplitude and C is the concentration in ppm.
    ///
    /// # Arguments
    ///
    /// * `peak` - Peak to convert; its own fault is passed on
    ///
    /// # Returns
    ///
    /// The concentration and its status. The concentration is NaN when the status is not usable. It
    /// may be slightly negative near zero: replacing these values by zero would bias every average
    /// and hide an offset of the calibration.
    fn calculate_concentration(&self, peak: &PeakResult) -> (f64, MeasurementStatus) {
        if !peak.status.is_usable() {
            return (f64::NAN, peak.status);
        }
        // The modulus: around zero a lock-in gives negative values, which are good measurements. Set the
        // threshold to 0 to publish them.
        if peak.amplitude.abs() < self.min_amplitude_threshold {
            return (f64::NAN, MeasurementStatus::SignalTooLow);
        }

        let a = f64::from(peak.amplitude);
        let concentration = self
            .polynomial_coefficients
            .iter()
            .rev()
            .fold(0.0, |sum, coefficient| sum * a + coefficient);

        let max = f64::from(self.max_concentration_ppm);
        if !concentration.is_finite() {
            // A coefficient or the amplitude is wrong. `max` and `min` would turn NaN into a limit
            // of the range, thus into a credible value.
            (f64::NAN, MeasurementStatus::CalculationFailed)
        } else if concentration > max {
            (max, MeasurementStatus::OverRange)
        } else {
            (concentration, MeasurementStatus::Valid)
        }
    }

    /// Publish the concentration calculated from a peak
    ///
    /// This method stores the concentration result under this node's ID in the shared state
    /// and maintains the legacy fields for backward compatibility.
    ///
    /// # Arguments
    ///
    /// * `peak` - The source peak result used for calculation; its date becomes the one of the
    ///   concentration, so that a peak read twice does not look new
    fn publish_concentration(&mut self, peak: &PeakResult) {
        let (concentration, status) = self.calculate_concentration(peak);
        if self.processing_count % 100 == 0 {
            info!(
                "Concentration node '{}': {:.2} ppm ({}) from amplitude {:.3e} with coefficients {:?} (source: {})",
                self.id,
                concentration,
                status,
                peak.amplitude,
                self.polynomial_coefficients,
                self.computing_peak_finder_id.as_deref().unwrap_or("latest")
            );
        }

        let result = ConcentrationResult {
            concentration_ppm: concentration,
            status,
            source_peak_finder_id: self
                .computing_peak_finder_id
                .as_deref()
                .unwrap_or("legacy")
                .to_string(),
            spectral_line_id: self.spectral_line_id.clone(),
            polynomial_coefficients: self.polynomial_coefficients,
            source_amplitude: peak.amplitude,
            source_frequency: peak.frequency,
            // The correction is not written: claiming it would make the result look better than it is
            temperature_compensated: false,
            timestamp: peak.timestamp,
            processing_metadata: std::collections::HashMap::new(),
        };
        let written = update_state(&self.shared_state, |state| {
            // Clients that only know the peaks read the concentration there.
            if let Some(source) = self
                .computing_peak_finder_id
                .as_ref()
                .and_then(|id| state.peak_results.get_mut(id))
            {
                source.concentration_ppm = status.is_usable().then_some(concentration as f32);
            }
            state.update_concentration_result(self.id.clone(), result);
        });
        if written.is_none() {
            warn!(
                "Concentration node '{}': shared state busy, result lost ({})",
                self.id, status
            );
            return;
        }

        if status.is_usable() {
            self.last_calculation_time = Some(SystemTime::now());
            self.calculation_count += 1;
        }
    }

    /// Get processing statistics
    ///
    /// # Returns
    ///
    /// Tuple of (processing_count, calculation_count)
    pub fn get_statistics(&self) -> (u64, u64) {
        (self.processing_count, self.calculation_count)
    }
}

impl ProcessingNode for ConcentrationNode {
    /// Process input data while performing concentration calculation
    ///
    /// This method implements the pass-through behavior characteristic of ComputingNodes:
    /// the input data is returned unchanged while concentration calculation is performed
    /// in parallel. Results are stored in the shared state for access by other nodes.
    ///
    /// # Arguments
    ///
    /// * `input` - Input data to pass through (unchanged)
    ///
    /// # Returns
    ///
    /// The same input data unchanged, allowing it to flow to the next node
    fn process(&mut self, input: ProcessingData) -> Result<ProcessingData> {
        self.processing_count += 1;

        let peak = update_state(&self.shared_state, |state| {
            if let Some(source_id) = &self.computing_peak_finder_id {
                // Get data from specific PeakFinderNode
                return state.get_peak_result(source_id).cloned();
            }
            // Get most recent peak data or fall back to legacy data
            state.get_latest_peak_result().cloned().or_else(|| {
                Some(PeakResult {
                    frequency: state.peak_frequency?,
                    amplitude: state.peak_amplitude?,
                    concentration_ppm: None,
                    status: MeasurementStatus::Valid,
                    timestamp: state.last_update,
                    coherence_score: 1.0, // Default for legacy data
                    processing_metadata: std::collections::HashMap::new(),
                })
            })
        });

        match peak {
            Some(Some(peak)) => self.publish_concentration(&peak),
            // Normal while the first FFT window fills up: there is no old value to invalidate.
            Some(None) => debug!(
                "Concentration node '{}': no peak data yet from source '{}'",
                self.id,
                self.computing_peak_finder_id.as_deref().unwrap_or("latest")
            ),
            None => warn!(
                "Concentration node '{}': shared state busy, frame ignored",
                self.id
            ),
        }

        // Pass input data through unchanged
        Ok(input)
    }

    /// Get the node type identifier
    ///
    /// # Returns
    ///
    /// Static string identifying this node type
    fn node_type(&self) -> &str {
        "computing_concentration"
    }

    /// Get the unique node identifier
    ///
    /// # Returns
    ///
    /// Reference to this node's unique ID
    fn node_id(&self) -> &str {
        &self.id
    }

    /// Check if this node can accept the given input type
    ///
    /// ConcentrationNode can process any data type (pass-through)
    fn accepts_input(&self, _input: &ProcessingData) -> bool {
        true // Pass-through node accepts any input
    }

    /// Get the expected output type for the given input
    ///
    /// ConcentrationNode is a pass-through node, so output type matches input type
    fn output_type(&self, input: &ProcessingData) -> Option<String> {
        match input {
            ProcessingData::AudioFrame(_) => Some("AudioFrame".to_string()),
            ProcessingData::SingleChannel { .. } => Some("SingleChannel".to_string()),
            ProcessingData::DualChannel { .. } => Some("DualChannel".to_string()),
            ProcessingData::PhotoacousticResult { .. } => Some("PhotoacousticResult".to_string()),
        }
    }

    /// Reset internal state
    ///
    /// Clears processing statistics and resets calculation state
    fn reset(&mut self) {
        self.processing_count = 0;
        self.calculation_count = 0;
        self.last_calculation_time = None;

        // Note: We don't reset shared state as other nodes might depend on it
        info!("Concentration node '{}': State reset", self.id);
    }

    /// Clone the node for graph reconfiguration
    fn clone_node(&self) -> Box<dyn ProcessingNode> {
        // The clone replaces this node in the graph: it must use the same shared state.
        let mut cloned = ConcentrationNode::new_with_shared_state(
            self.id.clone(),
            Some(Arc::clone(&self.shared_state)),
        )
        .with_polynomial_coefficients(self.polynomial_coefficients);
        cloned.temperature_compensation = self.temperature_compensation;

        if let Some(peak_finder_id) = &self.computing_peak_finder_id {
            cloned = cloned.with_peak_finder_source(peak_finder_id.clone());
        }

        if let Some(spectral_line_id) = &self.spectral_line_id {
            cloned = cloned.with_spectral_line_id(spectral_line_id.clone());
        }

        cloned.min_amplitude_threshold = self.min_amplitude_threshold;
        cloned.max_concentration_ppm = self.max_concentration_ppm;

        Box::new(cloned)
    }

    /// Check if this node supports hot-reload configuration updates
    fn supports_hot_reload(&self) -> bool {
        true // ConcentrationNode supports dynamic configuration updates
    }

    /// Update node configuration parameters
    ///
    /// Supports hot-reload of polynomial coefficients and other parameters
    ///
    /// # Arguments
    ///
    /// * `parameters` - JSON object with new parameter values
    ///
    /// # Returns
    ///
    /// Ok(true) if parameters were updated, Ok(false) if no changes, Err for invalid parameters
    fn update_config(&mut self, parameters: &serde_json::Value) -> Result<bool> {
        let mut updated = false;

        // Update polynomial coefficients
        if let Some(coeffs) = parameters.get("polynomial_coefficients") {
            if let Some(coeffs_array) = coeffs.as_array() {
                if coeffs_array.len() == 5 {
                    let mut new_coeffs = [0.0; 5];
                    for (i, coeff) in coeffs_array.iter().enumerate() {
                        if let Some(val) = coeff.as_f64() {
                            new_coeffs[i] = val;
                        } else {
                            return Err(anyhow!("Invalid polynomial coefficient at index {}", i));
                        }
                    }
                    if new_coeffs != self.polynomial_coefficients {
                        self.polynomial_coefficients = new_coeffs;
                        updated = true;
                        info!(
                            "Concentration node '{}': Updated polynomial coefficients to {:?}",
                            self.id, new_coeffs
                        );
                    }
                } else {
                    return Err(anyhow!(
                        "Polynomial coefficients array must have exactly 5 elements"
                    ));
                }
            }
        }

        // Update temperature compensation
        if let Some(temp_comp) = parameters.get("temperature_compensation") {
            if let Some(enabled) = temp_comp.as_bool() {
                if enabled != self.temperature_compensation {
                    self.set_temperature_compensation(enabled);
                    updated = true;
                    info!(
                        "Concentration node '{}': Temperature compensation set to {}",
                        self.id, enabled
                    );
                }
            }
        }

        // Update min amplitude threshold
        if let Some(threshold) = parameters.get("min_amplitude_threshold") {
            if let Some(val) = threshold.as_f64() {
                let new_threshold = val as f32;
                if (new_threshold - self.min_amplitude_threshold).abs() > f32::EPSILON {
                    self.min_amplitude_threshold = new_threshold.max(0.0);
                    updated = true;
                    info!(
                        "Concentration node '{}': Min amplitude threshold set to {}",
                        self.id, self.min_amplitude_threshold
                    );
                }
            }
        }

        // Update max concentration
        if let Some(max_conc) = parameters.get("max_concentration_ppm") {
            if let Some(val) = max_conc.as_f64() {
                let new_max = val as f32;
                if (new_max - self.max_concentration_ppm).abs() > f32::EPSILON {
                    self.max_concentration_ppm = new_max.max(0.0);
                    updated = true;
                    info!(
                        "Concentration node '{}': Max concentration set to {} ppm",
                        self.id, self.max_concentration_ppm
                    );
                }
            }
        }

        // Update PeakFinder source binding
        if let Some(source_id) = parameters.get("computing_peak_finder_id") {
            if let Some(id_str) = source_id.as_str() {
                let new_source = if id_str.is_empty() {
                    None
                } else {
                    Some(id_str.to_string())
                };
                if new_source != self.computing_peak_finder_id {
                    self.computing_peak_finder_id = new_source.clone();
                    updated = true;
                    info!(
                        "Concentration node '{}': PeakFinder source set to {:?}",
                        self.id, new_source
                    );
                }
            }
        }

        Ok(updated)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Modbus server implementation for the photoacoustic water vapor analyzer
//!
//! For avoiding confusion with the Modbus master/slave terminology, this module uses
//! the terms "server" and "client" instead. The server is the device that provides data,
//! while the client is the device that requests data.
//!
//! The Modbus master is the device that requests data, while the Modbus slave is the device
//! that provides data. In other words, the Modbus master is here the client and the
//! Modbus slave is here the server.
//!
//! ## Register Map
//!
//! This implementation provides the following Modbus registers:
//!
//! ### Input Registers (Read Only)
//!
//! | Register Address | Description | Unit | Scaling |
//! |-----------------|-------------|------|---------|
//! | 0 | Resonance Frequency | Hz | ×10 (0.1 Hz resolution) |
//! | 1 | Signal Amplitude | - | ×1000 (0.001 resolution) |
//! | 2 | Gas Concentration | ppm | ×10 (0.1 ppm resolution) |
//! | 3 | Measurement Timestamp (Low Word) | epoch seconds | 1 |
//! | 4 | Measurement Timestamp (High Word) | epoch seconds | 1 |
//! | 5 | Status Code | - | 0=normal, 1=warning, 2=error |
//!
//! ### Holding Registers (Read/Write)
//!
//! | Register Address | Description | Unit | Default | Range |
//! |-----------------|-------------|------|---------|-------|
//! | 0 | Measurement Interval | seconds | 10 | 1-3600 |
//! | 1 | Averaging Count | samples | 20 | 1-100 |
//! | 2 | Gain Setting | - | 30 | 0-100 |
//! | 3 | Filter Strength | - | 40 | 0-100 |
//!
//! ## Protocol
//!
//! Framing, limits and exceptions come from the `analyzer-modbus` crate, shared with the other
//! SCTG analyzers. This module only knows the registers: it implements
//! [`analyzer_modbus::DataModel`], whatever the transport.
//!
//! ## Usage Example
//!
//! See the `examples/modbus_client.rs` file for a complete example of how to use
//! this server with a Modbus client.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use analyzer_modbus::{DataModel, Exception};
use log::debug;

use crate::processing::computing_nodes::SharedComputingState;
use crate::utility::PhotoacousticDataSource;

/// A Modbus TCP server implementation specific to the photoacoustic water vapor analyzer.
///
/// This server exposes input registers for read-only sensor values (like frequency,
/// amplitude, and concentration) and holding registers for read-write configuration
/// parameters (like measurement interval and gain).
///
/// The server is thread-safe and can handle multiple concurrent client connections.
///
/// ### Register Map
///
/// ## Input Registers (Read-Only)
///
/// These registers contain the latest measurement results:
///
/// - Register 0: Resonance frequency (Hz × 10, 0.1 Hz resolution)
/// - Register 1: Signal amplitude (× 1000, 0.001 resolution)
/// - Register 2: Water vapor concentration (ppm × 10, 0.1 ppm resolution)
/// - Register 3: Timestamp low word (UNIX epoch seconds)
/// - Register 4: Timestamp high word (UNIX epoch seconds)
/// - Register 5: Status code (0=normal, 1=warning, 2=error)
///
/// ## Holding Registers (Read-Write)
///
/// These registers contain configurable parameters:
///
/// - Register 0: Measurement interval (seconds), default: 10
/// - Register 1: Averaging count (samples), default: 20
/// - Register 2: Gain setting, default: 30
/// - Register 3: Filter strength, default: 40
///
/// ### Thread Safety
///
/// All registers are protected with `Mutex` within an `Arc` to allow safe
/// concurrent access from multiple client connections.
pub struct PhotoacousticModbusServer {
    /// Input registers (read-only values like measurements)
    pub input_registers: Arc<Mutex<HashMap<u16, u16>>>,

    /// Holding registers (read-write configuration values)
    pub holding_registers: Arc<Mutex<HashMap<u16, u16>>>,

    /// Reference to shared computing state for real-time data updates
    computing_state: Option<SharedComputingState>,
}

/// Register access for the Modbus transports.
///
/// Called on the threads of the transport, never on the async runtime. There are no coils and
/// no discrete inputs: function codes 1, 2, 5 and 15 are answered with "illegal function".
impl DataModel for PhotoacousticModbusServer {
    fn read_bits(&self, _address: u16, _count: u16) -> Result<Vec<bool>, Exception> {
        Err(Exception::IllegalFunction)
    }

    /// Holding registers (configuration values).
    fn read_registers(&self, address: u16, count: u16) -> Result<Vec<u16>, Exception> {
        register_read(&self.holding_registers.lock().unwrap(), address, count)
    }

    /// Input registers (measurements), refreshed from the computing state at every request.
    fn read_input_registers(&self, address: u16, count: u16) -> Result<Vec<u16>, Exception> {
        self.refresh_from_computing_state();
        register_read(&self.input_registers.lock().unwrap(), address, count)
    }

    fn write_bits(&self, _address: u16, _values: &[bool]) -> Result<(), Exception> {
        Err(Exception::IllegalFunction)
    }

    /// Holding registers. A request is applied entirely or not at all.
    fn write_registers(&self, address: u16, values: &[u16]) -> Result<(), Exception> {
        register_write(&mut self.holding_registers.lock().unwrap(), address, values)
    }
}

impl Default for PhotoacousticModbusServer {
    fn default() -> Self {
        Self::new()
    }
}

impl PhotoacousticModbusServer {
    /// Create a new Modbus server instance with default register values
    ///
    /// This initializes the server with predefined test values:
    ///
    /// ### Input Registers (Read-Only)
    /// - 0: 1234 (Resonance frequency in Hz)
    /// - 1: 5678 (Signal amplitude)
    /// - 2: 1000 (Water vapor concentration in ppm)
    /// - 3 & 4: Current UNIX timestamp
    ///
    /// ### Holding Registers (Read-Write)
    /// - 0: 10 (Measurement interval in seconds)
    /// - 1: 20 (Averaging count in samples)
    /// - 2: 30 (Gain setting)
    /// - 3: 40 (Filter strength)
    ///
    /// ### Returns
    ///
    /// A new `PhotoacousticModbusServer` instance ready to be used with a TCP server.
    pub fn new() -> Self {
        // Initialize input registers with measurement values (with proper scaling)
        let mut input_registers = HashMap::new();
        input_registers.insert(0, 1234 * 10); // Frequency in Hz × 10
        input_registers.insert(1, 5678); // Amplitude × 1000
        input_registers.insert(2, 1000 * 10); // Concentration in ppm × 10

        // Store current timestamp in two 16-bit registers
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as u32;

        input_registers.insert(3, (now & 0xFFFF) as u16); // Low word
        input_registers.insert(4, ((now >> 16) & 0xFFFF) as u16); // High word

        // Status register - 0 means normal operation
        input_registers.insert(5, 0);

        // Initialize holding registers with configuration values
        let mut holding_registers = HashMap::new();
        holding_registers.insert(0, 10); // Measurement interval (seconds)
        holding_registers.insert(1, 20); // Averaging count (samples)
        holding_registers.insert(2, 30); // Gain setting
        holding_registers.insert(3, 40); // Filter strength

        Self {
            input_registers: Arc::new(Mutex::new(input_registers)),
            holding_registers: Arc::new(Mutex::new(holding_registers)),
            computing_state: None,
        }
    }

    /// Create a new Modbus server instance with a computing state
    ///
    /// Similar to `new()`, but initializes the server with data from the provided
    /// computing state instead of static test values.
    ///
    /// ### Parameters
    ///
    /// * `computing_state` - A shared computing state containing photoacoustic measurements
    ///
    /// ### Returns
    ///
    /// A new `PhotoacousticModbusServer` instance ready to be used with a TCP server.
    pub fn with_computing_state(computing_state: &SharedComputingState) -> Self {
        let mut server = Self::new();

        // Store reference to computing state for live updates
        server.computing_state = Some(Arc::clone(computing_state));

        // Initialize with data from the computing state if available
        server.refresh_from_computing_state();

        server
    }

    /// Update the measurement data in the input registers
    ///
    /// This method allows updating the sensor measurement values that are
    /// exposed through the input registers. The floating-point values are
    /// scaled to fit into 16-bit registers with appropriate precision.
    ///
    /// ### Parameters
    ///
    /// * `frequency` - The resonance frequency (Hz)
    /// * `amplitude` - The signal amplitude
    /// * `concentration` - The water vapor concentration (ppm)
    ///
    /// ### Thread Safety
    ///
    /// This method acquires a lock on the input registers, ensuring thread-safe updates
    /// even when the server is handling client connections.
    ///
    /// ### Value Scaling
    ///
    /// The values are scaled as follows:
    /// * Frequency: multiplied by 10 (0.1 Hz resolution)
    /// * Amplitude: multiplied by 1000 (0.001 resolution)
    /// * Concentration: multiplied by 10 (0.1 ppm resolution)
    pub fn update_measurement_data(&self, frequency: f32, amplitude: f32, concentration: f32) {
        let mut input_regs = self.input_registers.lock().unwrap();

        // Scale and update the registers with the new data
        // For frequency, we want 0.1 Hz resolution, so multiply by 10
        let freq_scaled = (frequency * 10.0).round() as u16;
        input_regs.insert(0, freq_scaled);

        // For amplitude, we want 0.001 resolution, so multiply by 1000
        let amp_scaled = (amplitude * 1000.0).round() as u16;
        input_regs.insert(1, amp_scaled);

        // For concentration, we want 0.1 ppm resolution, so multiply by 10
        let conc_scaled = (concentration * 10.0).round() as u16;
        input_regs.insert(2, conc_scaled);

        // Update the timestamp
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as u32;

        input_regs.insert(3, (now & 0xFFFF) as u16); // Low word
        input_regs.insert(4, ((now >> 16) & 0xFFFF) as u16); // High word

        // Add status register - 0 means normal operation
        if frequency.is_nan() || amplitude.is_nan() || concentration.is_nan() {
            input_regs.insert(5, 2); // Error status if any value is NaN
        } else {
            input_regs.insert(5, 0); // Normal operation
        }

        debug!(
            "Updated Modbus input registers with new measurement data: freq={}, amp={}, conc={}",
            frequency, amplitude, concentration
        );
    }

    /// Update measurement data from a computing state
    ///
    /// This method reads the latest values from the shared computing state and
    /// updates the Modbus input registers accordingly. It supports both the legacy
    /// single peak finder mode and the new multi-peak finder mode.
    ///
    /// ### Parameters
    ///
    /// * `computing_state` - The shared computing state to read from
    /// * `node_id` - Optional node ID to get data from a specific peak finder.
    ///   If None, uses the most recent result across all nodes.
    ///
    /// ### Returns
    ///
    /// * `true` if the data was successfully updated
    /// * `false` if the computing state could not be read or contained no data
    pub fn update_from_computing_state(&self, computing_state: &SharedComputingState) -> bool {
        self.update_from_computing_state_with_node(computing_state, None)
    }

    /// Update measurement data from a computing state with specific node selection
    ///
    /// This method allows updating from a specific peak finder node or the most recent one.
    ///
    /// ### Parameters
    ///
    /// * `computing_state` - The shared computing state to read from
    /// * `node_id` - Optional node ID to get data from a specific peak finder.
    ///   If None, uses the most recent result across all nodes.
    ///
    /// ### Returns
    ///
    /// * `true` if the data was successfully updated
    /// * `false` if the computing state could not be read or contained no data
    pub fn update_from_computing_state_with_node(
        &self,
        computing_state: &SharedComputingState,
        node_id: Option<&str>,
    ) -> bool {
        if let Ok(state) = computing_state.try_read() {
            // Try to get data from specific node or most recent
            if let Some(node_id) = node_id {
                if let Some(result) = state.get_peak_result(node_id) {
                    let concentration = result.concentration_ppm.unwrap_or(f32::NAN);
                    self.update_measurement_data(result.frequency, result.amplitude, concentration);
                    debug!(
                        "Updated Modbus registers from computing state (node: {}): freq={:.2} Hz, amp={:.2} dB, conc={:.2} ppm",
                        node_id, result.frequency, result.amplitude, concentration
                    );
                    return true;
                }
            } else {
                // First try the most recent result from HashMap
                if let Some(result) = state.get_latest_peak_result() {
                    let concentration = result.concentration_ppm.unwrap_or(f32::NAN);
                    self.update_measurement_data(result.frequency, result.amplitude, concentration);
                    debug!(
                        "Updated Modbus registers from computing state (latest): freq={:.2} Hz, amp={:.2} dB, conc={:.2} ppm",
                        result.frequency, result.amplitude, concentration
                    );
                    return true;
                } else if let (Some(frequency), Some(amplitude)) =
                    (state.peak_frequency, state.peak_amplitude)
                {
                    // Fallback to legacy fields for backward compatibility
                    let concentration = state.concentration_ppm.unwrap_or(f32::NAN);
                    self.update_measurement_data(frequency, amplitude, concentration);
                    debug!(
                        "Updated Modbus registers from computing state (legacy): freq={:.2} Hz, amp={:.2} dB, conc={:.2} ppm",
                        frequency, amplitude, concentration
                    );
                    return true;
                }
            }

            debug!("Computing state does not contain sufficient measurement data (no peak results found)");
        } else {
            debug!("Could not read computing state for Modbus update");
        }
        false
    }

    /// Get available peak finder node IDs
    ///
    /// ### Parameters
    ///
    /// * `computing_state` - The shared computing state to read from
    ///
    /// ### Returns
    ///
    /// A vector of node IDs that have peak results available
    pub fn get_available_node_ids(&self, computing_state: &SharedComputingState) -> Vec<String> {
        if let Ok(state) = computing_state.try_read() {
            state.get_peak_finder_node_ids()
        } else {
            Vec::new()
        }
    }

    /// Refresh input registers from the stored computing state
    ///
    /// This method is called automatically before processing read requests
    /// to ensure the most up-to-date data is served.
    fn refresh_from_computing_state(&self) {
        if let Some(ref computing_state) = self.computing_state {
            self.update_from_computing_state(computing_state);
        }
    }

    /// Get the current configuration from holding registers
    ///
    /// ### Returns
    ///
    /// A tuple with configuration values:
    /// * Measurement interval (seconds)
    /// * Averaging count (samples)
    /// * Gain setting
    /// * Filter strength
    pub fn get_configuration(&self) -> (u16, u16, u16, u16) {
        let regs = self.holding_registers.lock().unwrap();

        let interval = *regs.get(&0).unwrap_or(&10);
        let averaging = *regs.get(&1).unwrap_or(&20);
        let gain = *regs.get(&2).unwrap_or(&30);
        let filter = *regs.get(&3).unwrap_or(&40);

        (interval, averaging, gain, filter)
    }
}

/// Addresses of a request, or `IllegalDataAddress` if one of them does not exist.
///
/// Computed on 32 bits: a request close to 65535 must be refused, not wrap to register 0.
fn checked_addresses(
    registers: &HashMap<u16, u16>,
    addr: u16,
    count: usize,
) -> Result<Vec<u16>, Exception> {
    (0..count)
        .map(|i| {
            u16::try_from(addr as usize + i)
                .ok()
                .filter(|a| registers.contains_key(a))
                .ok_or_else(|| {
                    // Not an error of the analyzer: a scanning client would flood the log.
                    debug!("Modbus: register {} not found", addr as usize + i);
                    Exception::IllegalDataAddress
                })
        })
        .collect()
}

/// Reads `cnt` consecutive registers from `addr`.
///
/// Returns [`Exception::IllegalDataAddress`] if any of them does not exist.
fn register_read(
    registers: &HashMap<u16, u16>,
    addr: u16,
    cnt: u16,
) -> Result<Vec<u16>, Exception> {
    let addresses = checked_addresses(registers, addr, cnt.into())?;
    Ok(addresses.iter().map(|a| registers[a]).collect())
}

/// Writes consecutive registers from `addr`.
///
/// Returns [`Exception::IllegalDataAddress`] if any of them does not exist. Every address is
/// checked before the first write: a refused request must not leave half of its values behind.
fn register_write(
    registers: &mut HashMap<u16, u16>,
    addr: u16,
    values: &[u16],
) -> Result<(), Exception> {
    let addresses = checked_addresses(registers, addr, values.len())?;
    for (a, value) in addresses.into_iter().zip(values) {
        registers.insert(a, *value);
    }
    Ok(())
}

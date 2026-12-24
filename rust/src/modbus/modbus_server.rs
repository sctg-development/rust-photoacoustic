// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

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
//! ### Input Registers (Read Only)
//!
//! | Address | Description | Unit | Scaling |
//! |---------|-------------|------|---------|
//! | 0 | Resonance frequency | Hz | ×10 |
//! | 1 | Signal amplitude, 0..65.5 only: prefer register 6 | dB | ×1000 |
//! | 2 | Gas concentration | ppm | ×10 |
//! | 3, 4 | Instant of the measurement, low then high word | UNIX seconds | 1 |
//! | 5 | Status | - | 0 = normal, 1 = over range, 2 = error |
//! | 6 | Signal amplitude, signed (two's complement) | dB | ×100 |
//!
//! The status is 2, and the values must not be used, when nothing was measured yet, when the last
//! measurement is older than [`MAX_AGE`] or when a value is missing. The analyzer refuses to give a
//! value when the converter saturates, when a microphone is silent and when no peak stands out of
//! the noise: the missing values then read 0, at once whatever the publication interval.
//!
//! The status is 1 when the true concentration is **higher** than the one shown: it exceeds the upper
//! limit of the concentration node, or the 6553.5 ppm that a register can hold. A client must treat
//! it as an alarm and never as a measurement. The frequency register stops at 6553.5 Hz too, with
//! the same status.
//!
//! The amplitudes are in dB, full scale being 60 dB. The concentration stops at the upper limit of
//! the concentration node, and reads 0 for the slightly negative values that are normal without gas.
//!
//! ### Holding Registers (Read/Write)
//!
//! | Address | Description | Range | Default | Acts on |
//! |---------|-------------|-------|---------|---------|
//! | 0 | Publication interval (s), 0 = every measurement | 0..3600 | 0 | input registers |
//! | 1 | Number of measurements averaged | 1..100 | 1 | input registers |
//! | 2 | Gain (dB, signed) | -60..60 | configuration | nearest `gain` node before the peak finder |
//! | 3 | Smoothing of the peak frequency (%) | 0..99 | configuration | first `computing_peak_finder` node |
//!
//! Writes need `modbus.write_enabled: true`: Modbus has no authentication and these registers
//! change the measurement. They act on the running application only, not on the configuration
//! file. Without a gain node before the peak finder, register 2 reads 0 and cannot be changed.
//! Registers 2 and 3 edit the shared configuration, which the processing graph watches and
//! applies within about one second.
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
    collections::VecDeque,
    ops::RangeInclusive,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use analyzer_modbus::{DataModel, Exception};
use log::{info, warn};
use serde_json::json;
use tokio::sync::RwLock;

use crate::config::Config;
use crate::processing::computing_nodes::{
    amplitude_to_db, is_recent, ComputingSharedData, MeasurementStatus, SharedComputingState,
    MAX_RESULT_AGE,
};

/// Age beyond which a measurement is reported as an error. Same limit as
/// [`ComputingSharedData::has_recent_peak_data`].
pub const MAX_AGE: Duration = MAX_RESULT_AGE;

/// Largest value of the averaging register, hence size of the history.
const MAX_AVERAGING: usize = 100;

/// Longest wait for the configuration lock. Its other users only hold it for a copy.
const LOCK_LIMIT: Duration = Duration::from_millis(500);

/// Status register values.
const STATUS_NORMAL: u16 = 0;
/// The value shown is only a lower limit of the real one.
const STATUS_OVER_RANGE: u16 = 1;
const STATUS_ERROR: u16 = 2;

/// Allowed values of the holding registers, by address. The gain is signed (two's complement).
/// The smoothing stops at 99 %: at 100 % the frequency would never move again.
const HOLDING_RANGES: [RangeInclusive<i16>; 4] =
    [0..=3600, 1..=MAX_AVERAGING as i16, -60..=60, 0..=99];

/// One result of the processing graph.
#[derive(Debug, Clone, Copy)]
struct Measurement {
    /// NaN when the peak finder refused the signal.
    frequency: f32,
    /// Linear (1.0 = full scale). The average is made on this value, then converted into dB.
    amplitude: f32,
    /// NaN when no concentration node processes this peak, or when it has no value.
    concentration: f32,
    /// The concentration node stopped at its upper limit.
    over_range: bool,
    /// Instant of the peak detection.
    at: SystemTime,
}

/// Measurements received and published, protected together so that a client never reads the
/// frequency of one measurement with the concentration of another.
#[derive(Debug)]
struct Publication {
    /// Seconds between two publications (holding register 0).
    interval_s: u16,
    /// Number of measurements averaged (holding register 1).
    averaging: u16,
    /// Latest measurements, newest last.
    history: VecDeque<Measurement>,
    /// Average shown by the input registers, and when it was published.
    published: Option<(Measurement, Instant)>,
}

/// Registers of the analyzer, served by any transport of `analyzer-modbus`.
///
/// One instance is shared by every client. All methods are synchronous and may be called from
/// any thread: the async locks of the application are only tried, never awaited.
pub struct PhotoacousticModbusServer {
    /// Results of the processing graph.
    computing_state: SharedComputingState,
    /// Shared configuration, edited by holding registers 2 and 3.
    config: Arc<RwLock<Config>>,
    /// `modbus.write_enabled` at start.
    write_enabled: bool,
    publication: Mutex<Publication>,
}

/// Latest peak of the graph with its concentration.
///
/// With several peak finders, always the same one while it works: the first in alphabetical order.
/// They date their results with the same frame, so "the latest" would change at random.
fn latest_measurement(state: &ComputingSharedData) -> Option<Measurement> {
    let Some((id, peak)) = state
        .peak_results
        .iter()
        .max_by_key(|(id, r)| (is_recent(r.timestamp), std::cmp::Reverse(*id)))
    else {
        // Fields kept for the producers that do not identify their node.
        return Some(Measurement {
            frequency: state.peak_frequency?,
            amplitude: state.peak_amplitude?,
            concentration: state.concentration_ppm.unwrap_or(f32::NAN),
            over_range: false,
            at: state.last_update,
        });
    };
    let results = || {
        state
            .concentration_results
            .values()
            .filter(|c| c.source_peak_finder_id == *id || c.source_peak_finder_id == "legacy")
            .filter(|c| is_recent(c.timestamp))
    };
    // A new peak has no concentration for the short time the concentration node takes. The one of
    // the previous frame avoids a false error; "legacy" is the source name written by a node that
    // follows the latest peak instead of a given one.
    let concentration = peak.concentration_ppm.or_else(|| {
        results()
            .max_by_key(|c| c.timestamp)
            .map(|c| c.concentration_ppm as f32)
    });
    Some(Measurement {
        frequency: peak.frequency,
        amplitude: peak.amplitude,
        concentration: concentration.unwrap_or(f32::NAN),
        over_range: results().any(|c| c.status == MeasurementStatus::OverRange),
        at: peak.timestamp,
    })
}

impl Publication {
    /// Adds a measurement (ignored if already known) and publishes the average when it is due.
    fn ingest(&mut self, m: Measurement) {
        if let Some(last) = self.history.back() {
            if last.at == m.at {
                // Read a first time before the concentration node had finished: complete it.
                if last.concentration.is_finite() || !m.concentration.is_finite() {
                    return;
                }
                self.history.pop_back();
            }
        }
        if let Some(last) = self.history.back() {
            // Values from before an interruption must not be averaged with the new ones.
            let gap = m.at.duration_since(last.at).unwrap_or_default();
            if gap > MAX_AGE {
                self.history.clear();
                self.published = None;
            }
        }
        if self.history.len() == MAX_AVERAGING {
            self.history.pop_front();
        }
        self.history.push_back(m);

        let interval = Duration::from_secs(self.interval_s.into());
        // A published error is replaced at once, and an error is published at once, whatever the
        // interval: with one hour, the last good value would hide a fault for an hour.
        let due = m.concentration.is_nan()
            || self
                .published
                .is_none_or(|(p, when)| when.elapsed() >= interval || p.concentration.is_nan());
        if due {
            self.published = Some((self.average(m.at), Instant::now()));
        }
    }

    /// Mean of the latest `averaging` measurements (fewer just after the start). A missing value
    /// makes the mean NaN, hence an error status: it is never silently left out.
    fn average(&self, at: SystemTime) -> Measurement {
        let n = self.history.len().min(self.averaging.into());
        let mean = |value: fn(&Measurement) -> f32| {
            let sum: f64 = self
                .history
                .iter()
                .rev()
                .take(n)
                .map(|m| f64::from(value(m)))
                .sum();
            (sum / n as f64) as f32
        };
        Measurement {
            frequency: mean(|m| m.frequency),
            amplitude: mean(|m| m.amplitude),
            concentration: mean(|m| m.concentration),
            // One limited value is enough to make the mean too low.
            over_range: self.history.iter().rev().take(n).any(|m| m.over_range),
            at,
        }
    }

    /// Input registers 0 to 6.
    fn input_registers(&self) -> [u16; 7] {
        let Some((m, _)) = self.published else {
            // Nothing measured: zeros with an error status, never plausible values.
            return [0, 0, 0, 0, 0, STATUS_ERROR, 0];
        };
        // The age is that of the latest measurement received: with a long interval the published
        // one is old by design.
        let alive = self.history.back().is_some_and(|last| is_recent(last.at));
        let complete = [m.frequency, m.amplitude, m.concentration]
            .iter()
            .all(|v| v.is_finite());
        let at =
            m.at.duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as u32;
        let level = amplitude_to_db(m.amplitude);
        let limit = f32::from(u16::MAX) / 10.0;
        let over_range = m.over_range || m.concentration > limit || m.frequency > limit;
        // Float to integer conversions saturate, and turn NaN into 0.
        [
            (m.frequency * 10.0).round() as u16,
            (level * 1000.0).round() as u16,
            (m.concentration * 10.0).round() as u16,
            at as u16,
            (at >> 16) as u16,
            match (alive && complete, over_range) {
                (false, _) => STATUS_ERROR,
                (true, true) => STATUS_OVER_RANGE,
                (true, false) => STATUS_NORMAL,
            },
            // Register 1 shows 0 below 0 dB and stops at 65.5 dB, two usual levels. It is kept as
            // is for the clients already installed.
            (level * 100.0).round() as i16 as u16,
        ]
    }
}

/// Node of the default graph controlled by holding register 2 or 3.
///
/// * 3: the first peak finder;
/// * 2: the nearest gain node upstream of that peak finder. A gain placed after it (to record or
///   to stream the signal) would leave the measurement unchanged. A lock-in takes the place of the
///   peak finder in a graph without one.
fn controlled_node(config: &Config, register: usize) -> Option<usize> {
    let graph = &config.processing.default_graph;
    let position = |id: &str| graph.nodes.iter().position(|n| n.id == id);
    let of_type = |t: &str| graph.nodes.iter().position(|n| n.node_type == t);
    if register == 3 {
        // A lock-in has no smoothing: its average is a duration, not a percentage.
        return of_type("computing_peak_finder");
    }
    let peak_finder = of_type("computing_peak_finder").or_else(|| of_type("computing_lock_in"))?;
    // Breadth first, against the flow. `seen` also ends the search on a (faulty) cyclic graph.
    let mut seen = vec![peak_finder];
    let mut next = 0;
    while let Some(&current) = seen.get(next) {
        if graph.nodes[current].node_type == "gain" {
            return Some(current);
        }
        for link in graph
            .connections
            .iter()
            .filter(|c| c.to == graph.nodes[current].id)
        {
            if let Some(source) = position(&link.from).filter(|i| !seen.contains(i)) {
                seen.push(source);
            }
        }
        next += 1;
    }
    None
}

/// Tries `lock` until it succeeds or [`LOCK_LIMIT`] elapses.
///
/// The blocking variants of the async lock panic inside a runtime, and an endless wait would
/// freeze every client.
fn lock_within_limit<T>(mut lock: impl FnMut() -> Option<T>) -> Result<T, Exception> {
    let start = Instant::now();
    loop {
        if let Some(guard) = lock() {
            return Ok(guard);
        }
        if start.elapsed() > LOCK_LIMIT {
            warn!("Modbus: configuration locked for too long");
            return Err(Exception::ServerDeviceFailure);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Part `address .. address + count` of a table, or `IllegalDataAddress` if it exceeds it.
fn slice(table: &[u16], address: u16, count: u16) -> Result<Vec<u16>, Exception> {
    let start = usize::from(address);
    table
        .get(start..start + usize::from(count))
        .map(<[u16]>::to_vec)
        .ok_or(Exception::IllegalDataAddress)
}

impl PhotoacousticModbusServer {
    /// Creates the registers of an analyzer.
    ///
    /// * `computing_state`: results of the processing graph;
    /// * `config`: shared configuration, watched by the processing graph;
    /// * `write_enabled`: accept the writes of holding registers.
    pub fn new(
        computing_state: SharedComputingState,
        config: Arc<RwLock<Config>>,
        write_enabled: bool,
    ) -> Self {
        Self {
            computing_state,
            config,
            write_enabled,
            publication: Mutex::new(Publication {
                interval_s: 0,
                averaging: 1,
                history: VecDeque::with_capacity(MAX_AVERAGING),
                published: None,
            }),
        }
    }

    /// Takes the latest result of the graph into account.
    ///
    /// Called by the daemon more often than the graph produces results, so that the average does
    /// not depend on how often the clients read, and before every read.
    pub fn sample(&self) {
        // Busy for the time of a copy: the next call will see the result.
        let latest = match self.computing_state.try_read() {
            Ok(state) => latest_measurement(&state),
            Err(_) => return,
        };
        if let Some(m) = latest {
            self.publication.lock().unwrap().ingest(m);
        }
    }

    /// Current values of the holding registers, as really applied.
    fn holding_registers(&self) -> Result<[u16; 4], Exception> {
        let (gain_db, smoothing) = {
            let config = lock_within_limit(|| self.config.try_read().ok())?;
            let number = |register, key| {
                let node =
                    &config.processing.default_graph.nodes[controlled_node(&config, register)?];
                node.parameters.get(key)?.as_f64()
            };
            (
                // Without a gain node the signal is not amplified: 0 dB.
                number(2, "gain_db").unwrap_or(0.0),
                // Default of `PeakFinderNode`.
                number(3, "smoothing_factor").unwrap_or(0.7),
            )
        };
        let p = self.publication.lock().unwrap();
        Ok([
            p.interval_s,
            p.averaging,
            gain_db.round() as i16 as u16,
            (smoothing * 100.0).round() as u16,
        ])
    }
}

/// Register access for the Modbus transports.
///
/// Called on the threads of the transport, never on the async runtime. There are no coils and
/// no discrete inputs: function codes 1, 2, 5 and 15 are answered with "illegal function".
impl DataModel for PhotoacousticModbusServer {
    fn read_bits(&self, _address: u16, _count: u16) -> Result<Vec<bool>, Exception> {
        Err(Exception::IllegalFunction)
    }

    fn read_registers(&self, address: u16, count: u16) -> Result<Vec<u16>, Exception> {
        slice(&self.holding_registers()?, address, count)
    }

    fn read_input_registers(&self, address: u16, count: u16) -> Result<Vec<u16>, Exception> {
        self.sample();
        let registers = self.publication.lock().unwrap().input_registers();
        slice(&registers, address, count)
    }

    fn write_bits(&self, _address: u16, _values: &[bool]) -> Result<(), Exception> {
        Err(Exception::IllegalFunction)
    }

    /// Applies a request entirely or not at all.
    ///
    /// A value equal to the current one is always accepted, so that a client can write the whole
    /// block to change one register, even without a gain node or with a configured value out of
    /// the range of the register.
    fn write_registers(&self, address: u16, values: &[u16]) -> Result<(), Exception> {
        if !self.write_enabled {
            return Err(Exception::IllegalFunction);
        }
        let current = self.holding_registers()?;
        slice(&current, address, values.len() as u16)?;
        let changes: Vec<(usize, i16)> = values
            .iter()
            .enumerate()
            .map(|(i, &v)| (usize::from(address) + i, v))
            .filter(|&(register, v)| current[register] != v)
            .map(|(register, v)| (register, v as i16))
            .collect();
        if changes.iter().any(|(r, v)| !HOLDING_RANGES[*r].contains(v)) {
            return Err(Exception::IllegalDataValue);
        }

        // The registers of the graph first: they are the ones that can still be refused.
        if changes.iter().any(|(r, _)| *r >= 2) {
            let mut config = lock_within_limit(|| self.config.try_write().ok())?;
            // Every node is found before the first change, so that a refusal changes nothing.
            let mut edits = Vec::new();
            for &(register, v) in changes.iter().filter(|(r, _)| *r >= 2) {
                let node = controlled_node(&config, register).ok_or(Exception::IllegalDataValue)?;
                edits.push(match register {
                    2 => (node, "gain_db", f64::from(v)),
                    _ => (node, "smoothing_factor", f64::from(v) / 100.0),
                });
            }
            for (node, key, value) in edits {
                let parameters = &mut config.processing.default_graph.nodes[node].parameters;
                // `parameters: null` is valid for a node left with its defaults.
                if !parameters.is_object() {
                    *parameters = json!({});
                }
                parameters[key] = json!(value);
            }
        }
        let mut p = self.publication.lock().unwrap();
        for &(register, v) in &changes {
            match register {
                0 => p.interval_s = v as u16,
                1 => p.averaging = v as u16,
                _ => {}
            }
            // Traceability: these registers change what the analyzer reports.
            info!("Modbus: holding register {register} set to {v}");
        }
        Ok(())
    }
}

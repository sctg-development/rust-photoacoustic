// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Modbus communication module
//!
//! This module provides Modbus TCP server functionality for the photoacoustic
//! water vapor analyzer, allowing external systems to read measurement data
//! and configure the analyzer via the Modbus protocol.
//!
//! ## Key Components
//!
//! - `PhotoacousticModbusServer`: The main server implementation that handles
//!   Modbus requests and provides access to measurement data.
//!
//! ## Usage
//!
//! The Modbus server can be started as part of the application daemon:
//!
//! ```no_run
//! use rust_photoacoustic::config::Config;
//! use rust_photoacoustic::daemon::launch_daemon::Daemon;
//! use std::sync::Arc;
//! use tokio::sync::RwLock;
//!
//! # async fn example() -> anyhow::Result<()> {
//! let config = Config::default();
//! let config_arc = Arc::new(RwLock::new(config));
//! let mut daemon = Daemon::new();
//! daemon.launch(config_arc).await?;
//! # Ok(())
//! # }
//! ```
//!
//! ## Register Map
//!
//! See [`modbus_server`].

pub mod modbus_server;
pub use modbus_server::PhotoacousticModbusServer;

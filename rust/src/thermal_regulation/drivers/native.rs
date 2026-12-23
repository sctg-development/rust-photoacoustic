// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Native I2C driver for Raspberry Pi (and any Linux board) hardware
//!
//! Talks to the I2C bus through the kernel character device (`/dev/i2c-N`), using the
//! `analyzer-hal` crate shared with the other SCTG analyzers. Enable the bus on a Raspberry Pi
//! with `dtparam=i2c_arm=on` and give the service user access to the device (group `i2c`).
//!
//! The bus is only available on Linux: on other systems [`NativeI2CDriver::new`] returns an
//! error immediately, so that a configuration naming a native bus fails when it is loaded
//! instead of at every temperature reading.

use crate::thermal_regulation::I2CBusDriver;
use anyhow::{anyhow, Result};

#[cfg(target_os = "linux")]
use analyzer_hal::bus::{device_present, read_register, write_register};
#[cfg(target_os = "linux")]
use analyzer_hal::linux::{open_i2c, I2cdev};
#[cfg(target_os = "linux")]
use std::sync::{Arc, Mutex};

/// Native I2C driver for Linux (Raspberry Pi)
pub struct NativeI2CDriver {
    device_path: String,
    /// The opened device. Transactions are blocking system calls of a few hundred
    /// microseconds, so they run on the blocking thread pool, never on the async executor.
    #[cfg(target_os = "linux")]
    bus: Arc<Mutex<I2cdev>>,
}

impl NativeI2CDriver {
    /// Opens the I2C character device (e.g. `/dev/i2c-1`).
    ///
    /// # Errors
    ///
    /// Fails when the device does not exist, when the process may not open it, or on a
    /// system other than Linux.
    pub fn new(device_path: &str) -> Result<Self> {
        #[cfg(target_os = "linux")]
        {
            let bus = open_i2c(device_path)?;
            Ok(Self {
                device_path: device_path.to_string(),
                bus: Arc::new(Mutex::new(bus)),
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(anyhow!(
                "the native I2C bus ('{device_path}') is only available on Linux"
            ))
        }
    }

    /// Path of the I2C device this driver was opened on.
    pub fn device_path(&self) -> &str {
        &self.device_path
    }

    /// Runs `f` on the bus, on the blocking thread pool.
    #[cfg(target_os = "linux")]
    async fn with_bus<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut I2cdev) -> Result<T> + Send + 'static,
    {
        let bus = Arc::clone(&self.bus);
        tokio::task::spawn_blocking(move || {
            let mut guard = bus
                .lock()
                .map_err(|_| anyhow!("the I2C bus lock is poisoned"))?;
            f(&mut guard)
        })
        .await
        .map_err(|e| anyhow!("I2C task failed: {e}"))?
    }
}

#[cfg(target_os = "linux")]
#[async_trait::async_trait]
impl I2CBusDriver for NativeI2CDriver {
    async fn read(&mut self, address: u8, register: u8, length: usize) -> Result<Vec<u8>> {
        self.with_bus(move |bus| Ok(read_register(bus, address, register, length)?))
            .await
    }

    async fn write(&mut self, address: u8, register: u8, data: &[u8]) -> Result<()> {
        let data = data.to_vec();
        self.with_bus(move |bus| Ok(write_register(bus, address, register, &data)?))
            .await
    }

    async fn device_present(&mut self, address: u8) -> Result<bool> {
        self.with_bus(move |bus| Ok(device_present(bus, address)))
            .await
    }
}

/// On systems without a Linux I2C stack no instance can exist (`new` fails), so these methods
/// are unreachable in practice; they report the same error rather than panicking.
#[cfg(not(target_os = "linux"))]
#[async_trait::async_trait]
impl I2CBusDriver for NativeI2CDriver {
    async fn read(&mut self, _address: u8, _register: u8, _length: usize) -> Result<Vec<u8>> {
        Err(anyhow!("the native I2C bus is only available on Linux"))
    }

    async fn write(&mut self, _address: u8, _register: u8, _data: &[u8]) -> Result<()> {
        Err(anyhow!("the native I2C bus is only available on Linux"))
    }

    async fn device_present(&mut self, _address: u8) -> Result<bool> {
        Err(anyhow!("the native I2C bus is only available on Linux"))
    }
}

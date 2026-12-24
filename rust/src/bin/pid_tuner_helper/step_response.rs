// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Step Response Test Implementation
//!
//! This module implements step response testing for PID tuning using the
//! thermal regulation driver abstraction. It provides controlled step inputs
//! and measures the system response for parameter identification.

use crate::StepResponseData;
use anyhow::{anyhow, Result};
use log::{debug, info};
use rust_photoacoustic::config::{thermal_regulation::ThermalRegulatorConfig, Config};
use rust_photoacoustic::thermal_regulation::{
    create_thermal_regulation_driver, ThermalRegulationDriver,
};
use std::time::{Duration, Instant};
use tokio::time::sleep;

/// Step response test controller
pub struct StepResponseTest {
    driver: Box<dyn ThermalRegulationDriver + Send + Sync>,
    regulator_config: ThermalRegulatorConfig,
    initial_temperature: f64,
}

impl StepResponseTest {
    /// Create a new step response test
    pub async fn new(config: &Config, regulator_config: &ThermalRegulatorConfig) -> Result<Self> {
        let thermal_config = &config.thermal_regulation;

        let bus_config = thermal_config
            .i2c_buses
            .get(&regulator_config.i2c_bus)
            .ok_or_else(|| anyhow!("I2C bus '{}' not found", regulator_config.i2c_bus))?;

        let mut driver = create_thermal_regulation_driver(bus_config, regulator_config)
            .map_err(|e| anyhow!("Failed to create thermal regulation driver: {}", e))?;

        // Initialize the driver
        driver
            .initialize()
            .await
            .map_err(|e| anyhow!("Failed to initialize thermal regulation driver: {}", e))?;

        // Get initial temperature
        let initial_temperature = driver
            .read_temperature()
            .await
            .map_err(|e| anyhow!("Failed to read initial temperature: {}", e))?;

        info!("Step response test initialized");
        info!("  Initial temperature: {:.1}°C", initial_temperature);
        info!(
            "  Driver status: {}",
            driver
                .get_status()
                .await
                .unwrap_or_else(|_| "Unknown".to_string())
        );

        Ok(Self {
            driver,
            regulator_config: regulator_config.clone(),
            initial_temperature,
        })
    }

    /// Perform a step response test
    ///
    /// The power is applied suddenly and stays constant while the temperature is recorded. It is
    /// always cut at the end, also after an error or Ctrl+C: the electronics would otherwise keep
    /// heating without anybody watching.
    ///
    /// ### Parameters
    ///
    /// * `step_amplitude` - Expected change of temperature in °C, negative to cool
    /// * `duration_seconds` - Duration of the recording after the step
    ///
    /// ### Returns
    ///
    /// The recorded data, where the step happens at the time zero.
    pub async fn perform_step_response(
        &mut self,
        step_amplitude: f64,
        duration_seconds: u64,
    ) -> Result<StepResponseData> {
        info!("Starting step response test");
        info!("  Step amplitude: {:.1}°C", step_amplitude);
        info!("  Duration: {} seconds", duration_seconds);

        let result = tokio::select! {
            result = self.record(step_amplitude, duration_seconds) => result,
            _ = tokio::signal::ctrl_c() => Err(anyhow!("Interrupted by the user")),
        };
        self.driver
            .apply_control_output(0.0)
            .await
            .map_err(|e| anyhow!("THE POWER COULD NOT BE CUT, unplug the regulator: {e:#}"))?;
        result
    }

    /// Apply the step and record the temperature. The caller must cut the power afterwards.
    async fn record(
        &mut self,
        step_amplitude: f64,
        duration_seconds: u64,
    ) -> Result<StepResponseData> {
        /// Recording before the step, whose average gives the starting temperature
        const REST_SECONDS: u64 = 10;
        let sampling_interval = Duration::from_secs(1);
        let mut data = StepResponseData {
            time: Vec::new(),
            temperature: Vec::new(),
            setpoint: Vec::new(),
            control_output: Vec::new(),
        };

        info!("Pre-stabilization period...");
        for i in 0..REST_SECONDS {
            data.time.push(i as f64 - REST_SECONDS as f64);
            data.temperature.push(self.driver.read_temperature().await?);
            data.setpoint.push(self.initial_temperature);
            data.control_output.push(0.0);
            sleep(sampling_interval).await;
        }

        let output = calculate_step_control_output(step_amplitude);
        let target = self.initial_temperature + step_amplitude;
        info!("Applying step input: {:.1}% control output", output);
        info!("Target temperature: {:.1}°C", target);

        // The step is the origin of the times: counted from the start of the rest, the ten seconds
        // of waiting would be taken for the dead time of the process.
        let step_time = Instant::now();
        // The power is sent again each second: some drivers stop by themselves without news.
        for i in 0..duration_seconds {
            self.driver.apply_control_output(output).await?;
            let temperature = self.driver.read_temperature().await?;
            let elapsed = step_time.elapsed().as_secs_f64();
            data.time.push(elapsed);
            data.temperature.push(temperature);
            data.setpoint.push(target);
            data.control_output.push(output);
            debug!("t={elapsed:.1}s, T={temperature:.2}°C, u={output:.1}%");

            if i % 30 == 0 {
                let progress = 100.0 * i as f64 / duration_seconds as f64;
                info!("Progress: {progress:.1}% - Current temperature: {temperature:.2}°C");
            }
            sleep(sampling_interval).await;
        }

        info!("Step response test completed");
        info!("  Samples collected: {}", data.time.len());
        Ok(data)
    }
}

/// Calculate appropriate control output for a given temperature step
fn calculate_step_control_output(step_amplitude: f64) -> f64 {
    // Simple heuristic: larger steps need more control effort
    // This is a rough approximation - in practice this would be based on
    // system identification or prior knowledge
    let base_output = step_amplitude * 10.0; // 10% output per degree
    base_output.clamp(-80.0, 80.0) // Limit to safe range
}

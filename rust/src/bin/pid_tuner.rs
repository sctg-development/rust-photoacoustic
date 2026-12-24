// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! PID Tuner Binary
//!
//! This binary provides automatic PID parameter tuning for thermal regulation
//! systems using various algorithms including Ziegler-Nichols and Cohen-Coon.
//! It generates HTML reports with SVG charts showing the tuning process.

use anyhow::{anyhow, Result};
use clap::{Parser, ValueEnum};
use log::{info, warn};
use rust_photoacoustic::config::{
    thermal_regulation::{I2CBusType, ThermalRegulatorConfig},
    Config,
};
use std::path::PathBuf;

mod pid_tuner_helper;
use crate::pid_tuner_helper::html_report::HtmlReportGenerator;
use crate::pid_tuner_helper::step_response::StepResponseTest;
use crate::pid_tuner_helper::tuning_algorithms::*;

/// PID Tuning algorithms supported
#[derive(Debug, Clone, ValueEnum)]
pub enum TuningAlgorithm {
    /// Ziegler-Nichols step response method
    ZieglerNichols,
    /// Cohen-Coon step response method
    CohenCoon,
    /// Manual tuning (interactive - TODO)
    Manual,
}

/// PID Tuner CLI arguments
#[derive(Parser, Debug)]
#[command(name = "pid_tuner")]
#[command(about = "PID parameter tuning for thermal regulation systems")]
#[command(version = "1.0.0")]
pub struct Args {
    /// Configuration file path
    #[arg(short, long, default_value = "config.yaml")]
    pub config: PathBuf,

    /// Thermal regulator ID to tune
    #[arg(short, long)]
    pub regulator_id: String,

    /// Tuning algorithm to use
    #[arg(short = 'm', long, value_enum, default_value = "ziegler-nichols")]
    pub method: TuningAlgorithm,

    /// Output HTML report file
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Step input amplitude (in temperature units)
    #[arg(short, long, default_value = "5.0")]
    pub step_amplitude: f64,

    /// Test duration in seconds
    #[arg(short = 'd', long, default_value = "300")]
    pub duration: u64,

    /// Interactive mode (for manual tuning)
    #[arg(short, long)]
    pub interactive: bool,

    /// Enable tuning real driver (default is mock driver only)
    #[arg(long, default_value = "false")]
    pub real_regulator: bool,

    /// Enable verbose logging
    #[arg(short, long)]
    pub verbose: bool,
}

/// Main tuning result structure
///
/// It keeps the recording next to the parameters: a report without its curve could not be checked.
#[derive(Debug, Clone)]
pub struct TuningResult {
    /// Proportional gain, in percent of power per °C
    pub kp: f64,
    /// Integral gain, in percent of power per °C and per second
    pub ki: f64,
    /// Derivative gain, in percent of power for a change of 1 °C per second
    pub kd: f64,
    /// Name of the method, shown in the report
    pub algorithm: String,
    /// Recording used by the calculation, drawn in the report
    pub step_response: StepResponseData,
    /// Description of the process found in the recording
    pub performance_metrics: PerformanceMetrics,
}

/// Performance metrics for the tuning
///
/// The first four describe the recording. The formulas only use the last three.
#[derive(Debug, Clone)]
pub struct PerformanceMetrics {
    /// Time from 10 % to 90 % of the response, in seconds
    pub rise_time: f64,
    /// Time after which the temperature stays within 2 % of its change, in seconds
    pub settling_time: f64,
    /// Part of the response above its final value, in percent
    pub overshoot: f64,
    /// Distance between the expected and the final temperature, in percent of the expected change
    pub steady_state_error: f64,
    /// Change of temperature per percent of power
    pub process_gain: f64,
    /// Time to reach 63.2 % of the response, counted after the dead time, in seconds
    pub time_constant: f64,
    /// Time during which the temperature does not answer yet, in seconds
    pub dead_time: f64,
}

/// Step response data for plotting
#[derive(Debug, Clone)]
pub struct StepResponseData {
    /// Seconds since the step, negative before it
    pub time: Vec<f64>,
    /// Measured temperature in °C
    pub temperature: Vec<f64>,
    /// Expected temperature in °C
    pub setpoint: Vec<f64>,
    /// Applied power, from -100 to 100 %
    pub control_output: Vec<f64>,
}

/// Run the test, compute the parameters and write the report
///
/// Nothing is written in the configuration file: the operator reads the parameters, judges them and
/// copies them.
#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    // Initialize logging
    let log_level = if args.verbose { "debug" } else { "info" };
    // Set before the logger reads it. A level given by the user in the environment is replaced.
    std::env::set_var("RUST_LOG", log_level);
    env_logger::init();

    info!("Starting PID Tuner v1.0.0");
    info!("Configuration file: {:?}", args.config);
    info!("Regulator ID: {}", args.regulator_id);
    info!("Tuning method: {:?}", args.method);

    // Load configuration
    let config = load_config(&args.config).await?;

    // Find the specified regulator
    let regulator_config = find_regulator_config(&config, &args.regulator_id)?;

    // The test applies a constant power without any regulation: real electronics must be asked for
    // explicitly, by someone standing next to them.
    if !args.real_regulator {
        // Verify it's using a mock driver for safety
        verify_mock_driver(&config, regulator_config)?;
    } else {
        info!("Real regulator tuning enabled - ensure safety precautions are followed");
    }

    info!(
        "Found regulator '{}' with driver {}",
        args.regulator_id, regulator_config.i2c_bus
    );

    // Perform the tuning
    let tuning_result = match args.method {
        TuningAlgorithm::ZieglerNichols => {
            info!("Running Ziegler-Nichols tuning...");
            perform_ziegler_nichols_tuning(&config, regulator_config, &args).await?
        }
        TuningAlgorithm::CohenCoon => {
            info!("Running Cohen-Coon tuning...");
            perform_cohen_coon_tuning(&config, regulator_config, &args).await?
        }
        TuningAlgorithm::Manual => {
            if args.interactive {
                info!("Starting interactive manual tuning...");
                return Err(anyhow!("Manual tuning not yet implemented - TODO"));
            } else {
                return Err(anyhow!("Manual tuning requires --interactive flag"));
            }
        }
    };

    // Display results
    display_tuning_results(&tuning_result);

    // Generate HTML report if requested
    if let Some(output_path) = args.output {
        info!("Generating HTML report: {:?}", output_path);
        generate_html_report(&tuning_result, &output_path)?;
        info!("HTML report generated successfully");
    }

    info!("PID tuning completed successfully");
    Ok(())
}

/// Load configuration from file
///
/// Only the thermal part is used, so the other settings are not validated here.
async fn load_config(config_path: &PathBuf) -> Result<Config> {
    let config_content = tokio::fs::read_to_string(config_path)
        .await
        .map_err(|e| anyhow!("Failed to read config file: {}", e))?;

    let config: Config = serde_yml::from_str(&config_content)
        .map_err(|e| anyhow!("Failed to parse config file: {}", e))?;

    if !config.thermal_regulation.enabled {
        return Err(anyhow!("Thermal regulation is disabled in configuration"));
    }

    Ok(config)
}

/// Find the specified regulator configuration
///
/// ### Errors
///
/// Returns an error if no regulator has this identifier.
fn find_regulator_config<'a>(
    config: &'a Config,
    regulator_id: &str,
) -> Result<&'a ThermalRegulatorConfig> {
    let thermal_config = &config.thermal_regulation;

    thermal_config
        .regulators
        .iter()
        .find(|r| r.id == regulator_id)
        .ok_or_else(|| anyhow!("Regulator '{}' not found in configuration", regulator_id))
}

/// Verify that the regulator is using a mock driver for safety
///
/// ### Errors
///
/// Returns an error if the bus is missing, or if it drives real electronics.
fn verify_mock_driver(config: &Config, regulator_config: &ThermalRegulatorConfig) -> Result<()> {
    let thermal_config = &config.thermal_regulation;

    let bus_config = thermal_config
        .i2c_buses
        .get(&regulator_config.i2c_bus)
        .ok_or_else(|| anyhow!("I2C bus '{}' not found", regulator_config.i2c_bus))?;

    if !matches!(bus_config.bus_type, I2CBusType::Mock) {
        return Err(anyhow!(
            "Safety check failed: Regulator '{}' is not using a mock driver. \
            PID tuning should only be performed with mock drivers for safety.",
            regulator_config.id
        ));
    }

    Ok(())
}

/// Perform Ziegler-Nichols tuning
///
/// Fast but aggressive: the temperature overshoots before it settles.
async fn perform_ziegler_nichols_tuning(
    config: &Config,
    regulator_config: &ThermalRegulatorConfig,
    args: &Args,
) -> Result<TuningResult> {
    let mut step_test = StepResponseTest::new(config, regulator_config).await?;

    info!("Performing step response test...");
    let step_response = step_test
        .perform_step_response(args.step_amplitude, args.duration)
        .await?;

    info!("Analyzing step response...");
    let metrics = analyze_step_response(&step_response)?;

    info!("Calculating Ziegler-Nichols parameters...");
    let zn_params = ZieglerNicholsCalculator::calculate_pid_parameters(&metrics)?;

    Ok(TuningResult {
        kp: zn_params.kp,
        ki: zn_params.ki,
        kd: zn_params.kd,
        algorithm: "Ziegler-Nichols".to_string(),
        step_response,
        performance_metrics: metrics,
    })
}

/// Perform Cohen-Coon tuning
///
/// Better than the other method when the dead time is long compared to the time constant.
async fn perform_cohen_coon_tuning(
    config: &Config,
    regulator_config: &ThermalRegulatorConfig,
    args: &Args,
) -> Result<TuningResult> {
    let mut step_test = StepResponseTest::new(config, regulator_config).await?;

    info!("Performing step response test...");
    let step_response = step_test
        .perform_step_response(args.step_amplitude, args.duration)
        .await?;

    info!("Analyzing step response...");
    let metrics = analyze_step_response(&step_response)?;

    info!("Calculating Cohen-Coon parameters...");
    let cc_params = CohenCoonCalculator::calculate_pid_parameters(&metrics)?;

    Ok(TuningResult {
        kp: cc_params.kp,
        ki: cc_params.ki,
        kd: cc_params.kd,
        algorithm: "Cohen-Coon".to_string(),
        step_response,
        performance_metrics: metrics,
    })
}

/// Identify the process from its response to a step of power
///
/// The process is described by three numbers: gain, dead time and time constant. The response is
/// first brought between 0 (before the step) and 1 (at the end), so that heating and cooling are
/// analyzed in the same way.
///
/// ### Errors
///
/// Returns an error if the recording is empty, or if the temperature did not move enough to tell the
/// response from the noise: any parameter computed from it would be a random number.
fn analyze_step_response(data: &StepResponseData) -> Result<PerformanceMetrics> {
    /// Smallest change that can be analyzed, in °C
    const SMALLEST_CHANGE: f64 = 0.5;

    // The step is at the time zero.
    let step = data.time.iter().position(|&t| t >= 0.0).unwrap_or(0);
    let (time, temperature) = (&data.time[step..], &data.temperature[step..]);
    let (Some(&final_temp), Some(&output), Some(&setpoint), Some(&end)) = (
        temperature.last(),
        data.control_output.last(),
        data.setpoint.last(),
        time.last(),
    ) else {
        return Err(anyhow!("Empty step response data"));
    };
    // The average of the rest is more precise than one reading.
    let initial_temp = match step {
        0 => temperature[0],
        _ => data.temperature[..step].iter().sum::<f64>() / step as f64,
    };
    let change = final_temp - initial_temp;
    if change.abs() < SMALLEST_CHANGE {
        return Err(anyhow!(
            "The temperature only changed by {change:.2} °C: increase the step or the duration"
        ));
    }

    let response: Vec<f64> = temperature
        .iter()
        .map(|t| (t - initial_temp) / change)
        .collect();
    // The last value is 1 by definition, so every level below is always reached.
    let reached = |level: f64| {
        let index = response.iter().position(|&r| r >= level);
        index.map_or(end, |i| time[i])
    };

    // The formulas need the final temperature. A test stopped too early gives a gain and a time
    // constant that are both too small, without any other sign of it.
    let before_the_end = response[response.len() * 9 / 10];
    if (1.0 - before_the_end).abs() > 0.02 {
        warn!("The temperature is still changing at the end: use a longer --duration");
    }

    let dead_time = reached(0.05);
    let highest = response.iter().copied().fold(1.0, f64::max);
    // From the last value outside ±2 % of the change, not of the temperature itself.
    let settling_time = match response.iter().rposition(|r| (r - 1.0).abs() > 0.02) {
        Some(i) => time[(i + 1).min(time.len() - 1)],
        None => 0.0,
    };

    Ok(PerformanceMetrics {
        rise_time: reached(0.9) - reached(0.1),
        settling_time,
        overshoot: 100.0 * (highest - 1.0),
        steady_state_error: 100.0 * ((setpoint - final_temp) / (setpoint - initial_temp)).abs(),
        // In °C per percent of power, the output of the regulator. Divided by the expected change of
        // temperature instead, the parameters would not depend on the power that was applied.
        process_gain: change / output,
        // Counted after the dead time, as the tuning formulas expect.
        time_constant: reached(0.632) - dead_time,
        dead_time,
    })
}

/// Display tuning results to console
fn display_tuning_results(result: &TuningResult) {
    println!("\n🎯 PID Tuning Results ({}):", result.algorithm);
    println!("   ╭─────────────────────────────────────────╮");
    println!("   │  Kp = {:.6}                       │", result.kp);
    println!("   │  Ki = {:.6}                       │", result.ki);
    println!("   │  Kd = {:.6}                       │", result.kd);
    println!("   ╰─────────────────────────────────────────╯");

    println!("\n📊 Performance Metrics:");
    println!(
        "   • Process Gain:       {:.3}",
        result.performance_metrics.process_gain
    );
    println!(
        "   • Time Constant:      {:.1} s",
        result.performance_metrics.time_constant
    );
    println!(
        "   • Dead Time:          {:.1} s",
        result.performance_metrics.dead_time
    );
    println!(
        "   • Rise Time:          {:.1} s",
        result.performance_metrics.rise_time
    );
    println!(
        "   • Settling Time:      {:.1} s",
        result.performance_metrics.settling_time
    );
    println!(
        "   • Overshoot:          {:.1} %",
        result.performance_metrics.overshoot
    );
    println!(
        "   • Steady-State Error: {:.2} %",
        result.performance_metrics.steady_state_error
    );

    // Provide recommendations
    println!("\n💡 Recommendations:");
    if result.performance_metrics.overshoot > 20.0 {
        println!("   ⚠️  High overshoot detected. Consider reducing Kp or increasing Kd.");
    }
    if result.performance_metrics.settling_time > 180.0 {
        println!("   ⚠️  Slow settling time. Consider increasing Ki for faster response.");
    }
    if result.performance_metrics.steady_state_error > 5.0 {
        println!("   ⚠️  High steady-state error. Consider increasing Ki.");
    }
    if result.performance_metrics.overshoot < 5.0
        && result.performance_metrics.settling_time < 120.0
    {
        println!("   ✅ Good balance between stability and response time.");
    }
}

/// Generate HTML report with SVG charts
fn generate_html_report(result: &TuningResult, output_path: &PathBuf) -> Result<()> {
    let report_generator = HtmlReportGenerator::new()?;
    report_generator.generate_report(result, output_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Response of a known process: gain, dead time and time constant are chosen here.
    fn recorded(gain: f64, dead: f64, tau: f64, output: f64) -> StepResponseData {
        let time: Vec<f64> = (-10..600).map(f64::from).collect();
        let temperature = time
            .iter()
            .map(|t| 25.0 + gain * output * (1.0 - (-(t - dead).max(0.0) / tau).exp()))
            .collect();
        StepResponseData {
            temperature,
            setpoint: vec![25.0 + output / 10.0; time.len()],
            control_output: time
                .iter()
                .map(|&t| if t < 0.0 { 0.0 } else { output })
                .collect(),
            time,
        }
    }

    /// The tuner must find again the process that produced the data, heating or cooling.
    #[test]
    fn a_known_process_is_identified() {
        for output in [50.0, -50.0] {
            let found = analyze_step_response(&recorded(0.2, 10.0, 60.0, output)).unwrap();
            assert!((found.process_gain - 0.2).abs() < 0.01, "{found:?}");
            // 5 % of the response is reached a little after the true dead time.
            assert!((found.dead_time - 13.0).abs() < 2.0, "{found:?}");
            assert!((found.time_constant - 57.0).abs() < 3.0, "{found:?}");
            assert!(
                found.overshoot < 0.1 && found.settling_time > 200.0,
                "{found:?}"
            );
        }
    }

    #[test]
    fn a_response_without_change_is_refused() {
        assert!(analyze_step_response(&recorded(0.001, 10.0, 60.0, 50.0)).is_err());
    }
}

// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Configuration of the front panel, the page common to every analyzer of the range
//!
//! Everything is optional: without this section, the panel shows each concentration node of the
//! processing graph, without threshold nor scale.

use anyhow::{ensure, Result};
use rocket_okapi::JsonSchema;
use serde::{Deserialize, Serialize};

/// Identity of the instrument and list of its channels.
///
/// ### Example
///
/// ```
/// use rust_photoacoustic::config::PanelConfig;
///
/// let panel: PanelConfig = serde_yml::from_str(
///     "site: Unit 12
/// channels:
///   - source: concentration_calculator
///     gas: CO2
///     high: 50.0
///     high_high: 80.0",
/// )
/// .unwrap();
/// assert_eq!(panel.channels[0].hysteresis_pct, 5.0);
/// panel.validate().unwrap();
/// ```
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct PanelConfig {
    /// Name of the instrument in the installation, shown as the title. Empty: not shown.
    pub site: String,
    /// Serial number of the instrument. Empty: not shown.
    pub serial: String,
    /// Channels, in the order of the page. Empty: one per concentration node.
    pub channels: Vec<PanelChannelConfig>,
}

/// One measured gas on the panel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PanelChannelConfig {
    /// Identifier of the concentration node of the processing graph that gives the value.
    pub source: String,
    /// Name of the gas, such as `CO2`.
    pub gas: String,
    /// Upper end of the scale (ppm). Without it, the page draws no scale.
    #[serde(default)]
    pub full_scale: Option<f64>,
    /// Threshold of the high alarm (ppm). Without it, this alarm does not exist.
    #[serde(default)]
    pub high: Option<f64>,
    /// Threshold of the high-high alarm (ppm). Without it, this alarm does not exist.
    #[serde(default)]
    pub high_high: Option<f64>,
    /// An alarm ends this many percent below its threshold. Default: 5, as for the action nodes.
    #[serde(default = "default_hysteresis")]
    pub hysteresis_pct: f64,
}

/// Same value as the alarms of the action nodes, which end at 95 % of their threshold.
fn default_hysteresis() -> f64 {
    5.0
}

impl PanelConfig {
    /// Checks what the JSON schema cannot express.
    ///
    /// The name of a source is not checked: the processing graph can be changed while the program
    /// runs, and a channel without source then shows a failure.
    ///
    /// ### Errors
    ///
    /// The first impossible setting, with the name of its channel
    pub fn validate(&self) -> Result<()> {
        // Their number is a byte in the format of the panel.
        ensure!(self.channels.len() <= 255, "panel: at most 255 channels");
        for channel in &self.channels {
            let name = &channel.source;
            let limits = [channel.high, channel.high_high, channel.full_scale];
            // Zero would be an alarm that never ends, since clean air is about zero.
            ensure!(
                limits.iter().flatten().all(|v| v.is_finite() && *v > 0.0),
                "panel channel '{name}': thresholds and full scale must be above 0"
            );
            if let (Some(high), Some(high_high)) = (channel.high, channel.high_high) {
                ensure!(
                    high <= high_high,
                    "panel channel '{name}': 'high' must not exceed 'high_high'"
                );
            }
            // At 100 % the alarm would only end below zero.
            ensure!(
                (0.0..100.0).contains(&channel.hysteresis_pct),
                "panel channel '{name}': 'hysteresis_pct' must be from 0 to less than 100"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Valid channel that each test makes wrong in its own way.
    fn channel() -> PanelChannelConfig {
        PanelChannelConfig {
            source: "node".into(),
            gas: "CO2".into(),
            full_scale: Some(100.0),
            high: Some(50.0),
            high_high: Some(80.0),
            hysteresis_pct: 5.0,
        }
    }

    /// Runs the validation on a single channel.
    fn check(channel: PanelChannelConfig) -> Result<()> {
        PanelConfig {
            channels: vec![channel],
            ..PanelConfig::default()
        }
        .validate()
    }

    #[test]
    fn impossible_settings_are_refused() {
        assert!(check(channel()).is_ok());
        // Inverted thresholds: the evacuation would come before the warning.
        let inverted = PanelChannelConfig {
            high: Some(90.0),
            ..channel()
        };
        assert!(check(inverted).unwrap_err().to_string().contains("'node'"));
        for limit in [0.0, -1.0, f64::NAN] {
            let wrong = PanelChannelConfig {
                high: Some(limit),
                ..channel()
            };
            assert!(check(wrong).is_err(), "{limit}");
        }
        let endless = PanelChannelConfig {
            hysteresis_pct: 100.0,
            ..channel()
        };
        assert!(check(endless).is_err());
    }
}

// Copyright (c) 2026 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! State of the instrument in the form shared by every analyzer of the range
//!
//! The page, its rules and its format come from the crate `analyzer-panel`. This module translates
//! what is specific to photoacoustics: a missing line, a silent microphone or a lock-in without
//! reference becomes a condition (NAMUR NE 107) and a message that any operator understands.
//!
//! [`PanelMonitor`] follows the alarms and the trend once per second, whether or not somebody looks
//! at the page: an alarm with hysteresis depends on what happened before.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use analyzer_alarms::{HighAlarms, Thresholds};
use analyzer_panel::{
    AlarmLevel, Channel, Condition, Detail, History, Identity, Message, Panel, Text,
};

use crate::config::panel::{PanelChannelConfig, PanelConfig};
use crate::processing::computing_nodes::{
    is_recent, ComputingSharedData, ConcentrationResult, MeasurementStatus, MAX_RESULT_AGE,
};

/// Alarms and trend, kept between two readings of the results.
pub struct PanelMonitor {
    /// Start of the program: the first result takes some seconds, which is not a failure.
    started: Instant,
    /// Alarms by concentration node. A change of the order of the channels does not mix them.
    alarms: HashMap<String, HighAlarms>,
    /// Trend of the last 24 hours.
    history: History,
}

impl Default for PanelMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl PanelMonitor {
    /// Creates a monitor without any alarm nor trend.
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            alarms: HashMap::new(),
            history: History::default(),
        }
    }

    /// Follows the alarms and the trend. To be called about once per second.
    ///
    /// ### Parameters
    ///
    /// * `config` - Read again at each call, so that new thresholds apply without a restart
    /// * `state` - Results of the processing graph
    pub fn update(&mut self, config: &PanelConfig, state: &ComputingSharedData) {
        // The same list as on the page: a channel that is not shown has no alarm either.
        for channel in channels(config, state) {
            // A missing value never ends an alarm: a fault does not mean that the gas has gone.
            // The action nodes follow the same rule.
            let Some(value) = usable(state.concentration_results.get(&channel.source)) else {
                continue;
            };
            let thresholds = Thresholds {
                // No threshold is a threshold that nothing reaches.
                high: channel.high.unwrap_or(f64::INFINITY),
                high_high: channel.high_high.unwrap_or(f64::INFINITY),
                hysteresis_pct: channel.hysteresis_pct,
            };
            let alarms = self.alarms.entry(channel.source.clone()).or_default();
            // Only the changes are written: one line per second would bury the log.
            let before = *alarms;
            alarms.update(value, &thresholds);
            if before != *alarms {
                log::warn!(
                    "Panel alarm of '{}' at {value:.2} ppm: high {}, high-high {}",
                    channel.source,
                    alarms.high,
                    alarms.high_high
                );
            }
        }
        // Without the faults: the trend only keeps the values.
        let panel = self.panel(config, Some(state), &[]);
        self.history.record(&panel);
    }

    /// Present state of the instrument.
    ///
    /// The summary, the order of the messages and the removal of the value of a channel in failure
    /// are the work of [`Panel::new`]: they are the same for every analyzer.
    ///
    /// Built from the results at each request, never from a copy: results that no longer change
    /// become old, and are then shown as a failure.
    ///
    /// ### Parameters
    ///
    /// * `state` - Results of the processing graph, `None` when this program does not measure
    /// * `faults` - Parts of the program that have stopped
    pub fn panel(
        &self,
        config: &PanelConfig,
        state: Option<&ComputingSharedData>,
        faults: &[String],
    ) -> Panel {
        // Read at each request: a corrected name is visible at once.
        let identity = Identity {
            // The principle is enough: this public program has no commercial name to show.
            model: "Photoacoustic analyzer".into(),
            principle: Text::new(
                "Laser photoacoustics",
                "Photoacoustique laser",
                "激光光声法",
            ),
            serial: config.serial.clone(),
            site: config.site.clone(),
            version: env!("CARGO_PKG_VERSION").into(),
        };
        // The measurement itself is judged by the age of its results. Another part, such as the
        // Modbus server, is a work for the maintenance and does not make the value wrong.
        let mut messages: Vec<Message> = faults
            .iter()
            .map(|fault| Message {
                channel: None,
                condition: Condition::MaintenanceRequired,
                code: String::new(),
                text: Text::same(fault.as_str()),
            })
            .collect();
        // Built with the messages, which bear the same numbers.
        let mut shown = Vec::new();
        match state {
            // The usual case.
            Some(state) => {
                for (number, channel) in (1u8..).zip(channels(config, state)) {
                    let result = state.concentration_results.get(&channel.source);
                    // First the meaning, then the drawing: both the channel and its message use
                    // it.
                    let reading = self.reading(result);
                    messages.extend(reading.message(number));
                    shown.push(self.channel(number, &channel, result, &reading));
                }
                // A graph without concentration node, or that has not started yet.
                if shown.is_empty() {
                    messages.push(no_channel(self.is_starting()));
                }
            }
            // A program that only records or replays sound: honest, but useless as an analyzer.
            None => messages.push(Message {
                channel: None,
                condition: Condition::Failure,
                code: String::new(),
                text: Text::new(
                    "The measurement is disabled in the configuration",
                    "La mesure est désactivée dans la configuration",
                    "配置中已禁用测量",
                ),
            }),
        }
        Panel::new(identity, shown, messages)
    }

    /// Trend, in the format of the page.
    pub fn history_json(&self) -> String {
        self.history.to_json()
    }

    /// The program has not had the time to give a result yet.
    fn is_starting(&self) -> bool {
        self.started.elapsed() <= MAX_RESULT_AGE
    }

    /// Meaning of the latest result of a node for an operator.
    fn reading(&self, result: Option<&ConcentrationResult>) -> Reading {
        match result {
            // A recent result, usable or not: its status tells everything.
            Some(result) if is_recent(result.timestamp) => Reading::of(result.status),
            // The sound card and the filters need some seconds.
            _ if self.is_starting() => Reading::new(
                Condition::FunctionCheck,
                Text::new("Starting", "Démarrage", "启动中"),
                None,
            ),
            // Sound card unplugged, processing stopped, or a source that does not exist.
            _ => Reading::new(
                Condition::Failure,
                NO_MEASUREMENT,
                Some(Text::new(
                    "No result for more than 30 seconds: check the sound input and the source of the channel",
                    "Aucun résultat depuis plus de 30 secondes : vérifiez l’entrée son et la source de la voie",
                    "超过 30 秒无结果：请检查声音输入和通道来源",
                )),
            ),
        }
    }

    /// Channel as shown on the page.
    ///
    /// ### Parameters
    ///
    /// * `number` - From 1, in the order of the page
    /// * `result` - Latest result of the node, even too old: only a usable one gives a value
    /// * `reading` - Meaning of this result, see [`PanelMonitor::reading`]
    fn channel(
        &self,
        number: u8,
        config: &PanelChannelConfig,
        result: Option<&ConcentrationResult>,
        reading: &Reading,
    ) -> Channel {
        // The calibration gives ppm, and every threshold is in the same unit.
        let mut channel = Channel::new(number, &config.gas, "ppm");
        channel.value = usable(result);
        channel.over_range = result.is_some_and(|r| r.status == MeasurementStatus::OverRange);
        channel.activity = reading.activity.clone();
        channel.condition = reading.condition;
        // Copied from the monitor: the hysteresis cannot be found from the present value alone.
        channel.alarm = match self.alarms.get(&config.source) {
            Some(alarms) if alarms.high_high => AlarmLevel::HighHigh,
            Some(alarms) if alarms.high => AlarmLevel::High,
            _ => AlarmLevel::None,
        };
        channel.high = config.high;
        channel.high_high = config.high_high;
        channel.full_scale = config.full_scale;
        // They describe the line that gave the value: without value, they would describe noise.
        if let Some(result) = result.filter(|_| channel.value.is_some()) {
            // What the operator compares with the values of the last calibration.
            channel.details = vec![
                Detail::new(
                    Text::new("Acoustic frequency", "Fréquence acoustique", "声频"),
                    format!("{:.1}", result.source_frequency),
                    "Hz",
                ),
                Detail::new(
                    Text::new("Signal amplitude", "Amplitude du signal", "信号幅度"),
                    // Its range covers several decades: a fixed number of decimals would show 0.
                    format!("{:.2e}", result.source_amplitude),
                    "",
                ),
            ];
        }
        channel
    }
}

/// Words shown in place of the activity when nothing usable comes from the graph.
const NO_MEASUREMENT: Text = Text::new("No measurement", "Pas de mesure", "无测量");

/// Channels of the configuration or, without any, one per concentration node.
///
/// The second case is for a first start: the page then shows something before any setting. It has no
/// threshold, since nobody but the user can choose one.
fn channels(config: &PanelConfig, state: &ComputingSharedData) -> Vec<PanelChannelConfig> {
    if !config.channels.is_empty() {
        return config.channels.clone();
    }
    // Only the nodes that have already given a result are known here.
    let mut sources: Vec<_> = state.concentration_results.iter().collect();
    // The order of a `HashMap` changes at each start, and the operator learns places.
    sources.sort_by_key(|(source, _)| *source);
    sources
        .into_iter()
        // More channels than this are described in the configuration, which has its own check.
        .take(255)
        .map(|(source, result)| PanelChannelConfig {
            source: source.clone(),
            // `CO2_4.26um`: gas, then line. The identifier of the node is better than nothing.
            gas: result
                .spectral_line_id
                .as_deref()
                .and_then(|line| line.split('_').next())
                .filter(|gas| !gas.is_empty())
                .unwrap_or(source)
                .to_string(),
            full_scale: None,
            high: None,
            high_high: None,
            // Without threshold there is no alarm, hence no hysteresis.
            hysteresis_pct: 0.0,
        })
        .collect()
}

/// Concentration of a result that is recent and usable.
///
/// The single place that decides it, for the page as well as for the alarms: they must never
/// disagree. An over-range result counts, with the limit of the calibration as its value.
fn usable(result: Option<&ConcentrationResult>) -> Option<f64> {
    result
        .filter(|r| r.status.is_usable() && is_recent(r.timestamp))
        .map(|r| r.concentration_ppm)
        // Checked again: the alarms must never receive a value that is not a number.
        .filter(|value| value.is_finite())
}

/// Message shown while the graph gives no channel at all.
///
/// An empty page would look like a page that has not been loaded.
fn no_channel(starting: bool) -> Message {
    // Same difference as for a channel: a start is not a failure.
    let (condition, text) = if starting {
        (
            Condition::FunctionCheck,
            Text::new(
                "Waiting for the first measurement",
                "En attente de la première mesure",
                "等待首次测量",
            ),
        )
    } else {
        (
            Condition::Failure,
            Text::new(
                "The processing graph gives no concentration: check its concentration nodes",
                "Le graphe de traitement ne donne aucune concentration : vérifiez ses nœuds de concentration",
                "处理图未给出浓度：请检查其浓度节点",
            ),
        )
    };
    Message {
        channel: None,
        condition,
        code: String::new(),
        text,
    }
}

/// Status of a measurement in the words of the range.
struct Reading {
    /// Consequence for the instrument.
    condition: Condition,
    /// What the channel is doing, in two or three words.
    activity: Text,
    /// What to do, when there is something to do.
    advice: Option<Text>,
    /// Name of the status in the other interfaces, to find it in the manual and in the log.
    /// Empty when the reading does not come from a status.
    code: &'static str,
}

impl Reading {
    /// Reading that does not come from a status.
    fn new(condition: Condition, activity: Text, advice: Option<Text>) -> Self {
        Self {
            condition,
            activity,
            advice,
            code: "",
        }
    }

    /// Meaning of a status.
    ///
    /// Without gas, a peak finder sees no line: this is the normal state of a leak detector, and
    /// not a failure. A lock-in gives a real zero instead.
    fn of(status: MeasurementStatus) -> Self {
        use MeasurementStatus as Status;
        // Used twice: a value beyond the range is still a measurement.
        let measuring = Text::new("Measuring", "Mesure en cours", "测量中");
        let (condition, activity, advice) = match status {
            Status::Valid => (Condition::Normal, measuring, None),
            // Shown with its limit, because a leak must not look like a failure.
            Status::OverRange => (
                Condition::OutOfSpecification,
                measuring,
                Some(Text::new(
                    "Concentration above the calibrated range",
                    "Concentration au-dessus de la gamme étalonnée",
                    "浓度超出校准量程",
                )),
            ),
            // No message: nobody has anything to do.
            Status::NoPeak | Status::SignalTooLow => (
                Condition::Normal,
                Text::new(
                    "Below the detection limit",
                    "Sous la limite de détection",
                    "低于检测限",
                ),
                None,
            ),
            // Some seconds after a start or a change of setting: it ends by itself.
            Status::Averaging => (
                Condition::FunctionCheck,
                Text::new("Averaging", "Moyenne en cours", "平均中"),
                None,
            ),
            // The amplitude is underestimated: showing it would hide a high concentration.
            Status::Saturated => (
                Condition::Failure,
                NO_MEASUREMENT,
                Some(Text::new(
                    "Microphone saturated: the concentration may be high. Reduce the gain or the noise",
                    "Microphone saturé : la concentration est peut-être élevée. Réduisez le gain ou le bruit",
                    "麦克风饱和：浓度可能很高。请降低增益或噪声",
                )),
            ),
            // The most frequent fault on site: a connector.
            Status::SilentInput => (
                Condition::Failure,
                NO_MEASUREMENT,
                Some(Text::new(
                    "Silent microphone: check its cable and its power supply",
                    "Microphone muet : vérifiez son câble et son alimentation",
                    "麦克风无声：请检查电缆和电源",
                )),
            ),
            // Either the laser is no longer modulated, or its reference does not arrive.
            Status::NoReference => (
                Condition::Failure,
                NO_MEASUREMENT,
                Some(Text::new(
                    "No reference in phase with the light: check the modulation of the laser and its cable",
                    "Pas de référence en phase avec la lumière : vérifiez la modulation du laser et son câble",
                    "无与光同相的参考信号：请检查激光调制及其电缆",
                )),
            ),
            // Never seen with the filters provided, but a script of the user can do anything.
            Status::InvalidSamples | Status::CalculationFailed => (
                Condition::Failure,
                NO_MEASUREMENT,
                Some(Text::new(
                    "Impossible calculation: check the filters, the scripts and the calibration",
                    "Calcul impossible : vérifiez les filtres, les scripts et l’étalonnage",
                    "无法计算：请检查滤波器、脚本和校准",
                )),
            ),
        };
        Self {
            condition,
            activity,
            advice,
            code: status.as_str(),
        }
    }

    /// Message about a channel, `None` when there is nothing to do.
    fn message(&self, channel: u8) -> Option<Message> {
        self.advice.clone().map(|text| Message {
            channel: Some(channel),
            condition: self.condition,
            code: self.code.into(),
            text,
        })
    }
}

/// Time between two readings of the results.
///
/// Shorter than the time a person needs to react, and long enough to cost nothing.
pub const PANEL_PERIOD: Duration = Duration::from_secs(1);

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    /// Results of a graph with a single node, dated `age` ago.
    fn state(value: f64, status: MeasurementStatus, age: Duration) -> ComputingSharedData {
        let mut state = ComputingSharedData::default();
        state.update_concentration_result(
            "node".to_string(),
            ConcentrationResult {
                concentration_ppm: value,
                status,
                source_peak_finder_id: "peak".to_string(),
                spectral_line_id: Some("CO2_4.26um".to_string()),
                polynomial_coefficients: [0.0; 5],
                // A usual order of magnitude, that two decimals would show as 0.01.
                source_amplitude: 0.0123,
                source_frequency: 2000.0,
                temperature_compensated: false,
                timestamp: SystemTime::now() - age,
                processing_metadata: HashMap::new(),
            },
        );
        state
    }

    /// Recent result.
    fn now(value: f64, status: MeasurementStatus) -> ComputingSharedData {
        state(value, status, Duration::ZERO)
    }

    /// Channel with thresholds at 50 and 80 ppm.
    fn config() -> PanelConfig {
        serde_yml::from_str(
            "channels: [{source: node, gas: CO2, high: 50.0, high_high: 80.0, hysteresis_pct: 10.0}]",
        )
        .unwrap()
    }

    /// Monitor of a program that has been running for a while.
    fn running() -> PanelMonitor {
        PanelMonitor {
            started: Instant::now()
                // An `Instant` cannot be older than the start of the computer on some systems.
                .checked_sub(MAX_RESULT_AGE * 2)
                .expect("the computer has been on for a minute"),
            ..PanelMonitor::new()
        }
    }

    /// Without any configuration, the page is already useful.
    #[test]
    fn the_nodes_are_shown_without_configuration() {
        let state = now(12.5, MeasurementStatus::Valid);
        let panel = running().panel(&PanelConfig::default(), Some(&state), &[]);
        assert_eq!(panel.channels[0].gas, "CO2");
        assert_eq!(panel.channels[0].value, Some(12.5));
        // Frequency first, then amplitude.
        assert_eq!(panel.channels[0].details[1].value, "1.23e-2");
        assert_eq!(panel.condition, Condition::Normal);
    }

    /// The sequence of a leak: rise, fluctuation around the threshold, broken microphone, end.
    #[test]
    fn alarms_have_a_hysteresis_and_survive_a_fault() {
        let mut monitor = running();
        let config = config();
        // One second of the life of the instrument.
        let mut alarm = |value, status| {
            let state = now(value, status);
            monitor.update(&config, &state);
            monitor.panel(&config, Some(&state), &[]).alarm
        };
        use MeasurementStatus::{OverRange, SilentInput, Valid};
        assert_eq!(alarm(49.0, Valid), AlarmLevel::None);
        assert_eq!(alarm(51.0, Valid), AlarmLevel::High);
        // Ten percent below the threshold: still active at 46, over at 44.
        assert_eq!(alarm(46.0, Valid), AlarmLevel::High);
        // The value of an over-range result is the limit of the calibration.
        assert_eq!(alarm(100.0, OverRange), AlarmLevel::HighHigh);
        // The microphone is broken while the gas is there: the alarm must stay.
        assert_eq!(alarm(f64::NAN, SilentInput), AlarmLevel::HighHigh);
        // Both alarms end together when the gas has really gone.
        assert_eq!(alarm(44.0, Valid), AlarmLevel::None);
    }

    /// A clean cell is the usual state of a leak detector.
    #[test]
    fn no_line_is_not_a_failure() {
        let state = now(f64::NAN, MeasurementStatus::NoPeak);
        let panel = running().panel(&config(), Some(&state), &[]);
        assert_eq!(panel.condition, Condition::Normal);
        assert_eq!(panel.channels[0].value, None);
        assert!(panel.messages.is_empty());
    }

    /// The operator must know that the real concentration is higher than the number.
    #[test]
    fn over_range_shows_the_limit_and_says_so() {
        let state = now(100.0, MeasurementStatus::OverRange);
        let panel = running().panel(&config(), Some(&state), &[]);
        assert!(panel.channels[0].over_range);
        assert_eq!(panel.channels[0].value, Some(100.0));
        assert_eq!(panel.condition, Condition::OutOfSpecification);
    }

    /// Results that stop changing must not stay on the screen.
    #[test]
    fn an_old_or_missing_result_is_a_failure_except_at_the_start() {
        let old = state(12.5, MeasurementStatus::Valid, MAX_RESULT_AGE * 2);
        let missing = ComputingSharedData::default();
        // The two ways to have nothing: results that stopped, and none since the start.
        for state in [&old, &missing] {
            let panel = running().panel(&config(), Some(state), &[]);
            assert_eq!(panel.condition, Condition::Failure);
            assert_eq!(panel.channels[0].value, None);
            // The same results, just after the start of the program.
            let starting = PanelMonitor::new().panel(&config(), Some(state), &[]);
            assert_eq!(starting.condition, Condition::FunctionCheck);
        }
    }

    /// Every status that has no value says why, except the two normal situations.
    #[test]
    fn every_failure_has_an_advice() {
        use MeasurementStatus::*;
        // One of each kind: a new status without advice would leave the operator alone.
        for status in [
            Saturated,
            SilentInput,
            InvalidSamples,
            CalculationFailed,
            NoReference,
        ] {
            let state = now(f64::NAN, status);
            let panel = running().panel(&config(), Some(&state), &[]);
            assert_eq!(panel.condition, Condition::Failure, "{status}");
            assert_eq!(panel.messages[0].code, status.as_str());
        }
        // A lock-in that fills its average ends by itself: no advice is needed.
        let averaging = now(f64::NAN, Averaging);
        let panel = running().panel(&config(), Some(&averaging), &[]);
        assert_eq!(panel.condition, Condition::FunctionCheck);
    }

    /// The loss of an interface is not the loss of the measurement.
    #[test]
    fn a_stopped_part_keeps_the_value() {
        let state = now(12.5, MeasurementStatus::Valid);
        // As written by the daemon when a task ends by itself.
        let faults = ["modbus: port in use".to_string()];
        let panel = running().panel(&config(), Some(&state), &faults);
        // Not a failure: the concentration is still right.
        assert_eq!(panel.condition, Condition::MaintenanceRequired);
        assert_eq!(panel.channels[0].value, Some(12.5));
    }

    /// Three empty pages with three different reasons.
    #[test]
    fn a_program_that_measures_nothing_says_so() {
        let nothing = PanelConfig::default();
        let disabled = running().panel(&nothing, None, &[]);
        assert_eq!(disabled.condition, Condition::Failure);
        // The processing runs, but no node calculates a concentration.
        let empty = ComputingSharedData::default();
        // A graph with filters only.
        let no_node = running().panel(&nothing, Some(&empty), &[]);
        assert_eq!(no_node.condition, Condition::Failure);
        let starting = PanelMonitor::new().panel(&nothing, Some(&empty), &[]);
        assert_eq!(starting.condition, Condition::FunctionCheck);
    }
}

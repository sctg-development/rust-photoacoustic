// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Tests for the PhotoacousticModbusServer implementation
//!
//! The registers are served by the shared `analyzer-modbus` transport and read by `tokio-modbus`,
//! an independent client: a misreading of the standard shared by both sides is unlikely.
//!
//! What a supervision system relies on, and what is therefore tested:
//!
//! - a value is shown as valid (status 0) only if it was measured, recently and completely;
//! - a setting is shown only if it is applied, and is refused otherwise;
//! - a refused request changes nothing.
//!
//! The processing graph is replaced by direct writes in the shared state, to control the values
//! and their age. Its reaction to the settings is tested with the whole application in
//! `real_world_modbus_test.rs`.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio_modbus::prelude::*;

use rust_photoacoustic::config::{
    processing::{ConnectionConfig, NodeConfig},
    Config,
};
use rust_photoacoustic::modbus::PhotoacousticModbusServer;
use rust_photoacoustic::processing::computing_nodes::{
    ComputingSharedData, ConcentrationResult, MeasurementStatus, PeakResult, SharedComputingState,
};
use serde_json::json;
use tokio::sync::RwLock;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Stops the server at the end of a test, even a failed one.
struct ServerGuard(Arc<AtomicBool>);

impl Drop for ServerGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Serves `model` on a free port through the shared `analyzer-modbus` transport, as the daemon
/// does. The client of the tests is `tokio-modbus`, an independent implementation.
fn serve(model: PhotoacousticModbusServer) -> std::io::Result<(SocketAddr, ServerGuard)> {
    let stop = Arc::new(AtomicBool::new(false));
    let guard = ServerGuard(stop.clone());
    // Port 0: chosen by the system, so that the tests can run in parallel.
    // The listener is bound on return: no delay is needed before connecting.
    let (addr, _thread) = analyzer_modbus::tcp::start("127.0.0.1:0", Arc::new(model), stop)?;
    Ok((addr, guard))
}

/// Analyzer whose measurements and configuration are controlled by the test.
struct Analyzer {
    state: SharedComputingState,
    config: Arc<RwLock<Config>>,
    addr: SocketAddr,
    _guard: ServerGuard,
}

impl Analyzer {
    /// Graph with a peak finder (smoothing 0.5) between two gain nodes, no measurement yet.
    ///
    /// Only the gain before the peak finder (6 dB) changes the measurement. The other one comes
    /// first in the list: its place in the file must not matter.
    fn start(write_enabled: bool) -> std::io::Result<Self> {
        let node = |id: &str, node_type: &str, parameters| NodeConfig {
            id: id.into(),
            node_type: node_type.into(),
            parameters,
        };
        let mut config = Config::default();
        config.processing.default_graph.nodes = vec![
            node("record_gain", "gain", json!({"gain_db": 40.0})),
            node("amp", "gain", json!({"gain_db": 6.0})),
            node("filter", "filter", json!(null)),
            node(
                "peak",
                "computing_peak_finder",
                json!({"smoothing_factor": 0.5}),
            ),
        ];
        config.processing.default_graph.connections = [
            ("amp", "filter"),
            ("filter", "peak"),
            ("peak", "record_gain"),
        ]
        .map(|(from, to)| ConnectionConfig {
            from: from.into(),
            to: to.into(),
        })
        .to_vec();
        Self::with_config(config, write_enabled)
    }

    fn with_config(config: Config, write_enabled: bool) -> std::io::Result<Self> {
        let state = Arc::new(RwLock::new(ComputingSharedData::default()));
        let config = Arc::new(RwLock::new(config));
        let model = PhotoacousticModbusServer::new(state.clone(), config.clone(), write_enabled);
        let (addr, _guard) = serve(model)?;
        Ok(Self {
            state,
            config,
            addr,
            _guard,
        })
    }

    /// Stores a result as the graph does, detected at `at`.
    async fn measure(&self, frequency: f32, ppm: Option<f32>, at: SystemTime) {
        self.measure_level(frequency, 0.5, ppm, at).await;
    }

    /// Same as [`Self::measure`], with the amplitude of the signal in dB.
    ///
    /// Most tests do not depend on the level. Those that do must cover negative values: the
    /// microphone signal of a clean cell is far below the reference.
    async fn measure_level(&self, frequency: f32, level_db: f32, ppm: Option<f32>, at: SystemTime) {
        self.state.write().await.update_peak_result(
            "peak".into(),
            PeakResult {
                frequency,
                // The graph publishes linear amplitudes, 0 dB being one thousandth of full scale
                amplitude: 1e-3 * 10f32.powf(level_db / 20.0),
                concentration_ppm: ppm,
                status: Default::default(),
                timestamp: at,
                coherence_score: 1.0,
                processing_metadata: Default::default(),
            },
        );
    }

    /// Numeric parameter of a node, as the processing graph will see it.
    async fn parameter(&self, node: usize, key: &str) -> Option<f64> {
        let config = self.config.read().await;
        config.processing.default_graph.nodes[node].parameters[key].as_f64()
    }
}

/// Instant shown by input registers 3 and 4, low word first.
///
/// The Modbus standard does not define the order of the words of a 32-bit value: this one is part
/// of the interface of the analyzer and must not change.
fn instant(data: &[u16]) -> u64 {
    u64::from(data[3]) | u64::from(data[4]) << 16
}

/// The registers have a resolution of one second: the instants of the tests are compared after the
/// same rounding.
fn unix(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).unwrap().as_secs()
}

/// Before the first measurement: an error and no plausible value.
///
/// The analyzer needs a few seconds to fill its first FFT window. A client connected meanwhile
/// must not record a value that looks real.
/// This is what a client reads just after the start of the analyzer.
#[tokio::test]
async fn no_measurement_is_an_error() -> TestResult {
    let a = Analyzer::start(false)?;
    let mut ctx = tcp::connect(a.addr).await?;
    assert_eq!(
        ctx.read_input_registers(0, 7).await??,
        [0, 0, 0, 0, 0, 2, 0]
    );
    Ok(())
}

/// Every read shows the latest measurement with its own instant, on an open connection.
///
/// The instant is what lets a client detect by itself that two reads show the same measurement.
#[tokio::test]
async fn input_registers_follow_the_measurement() -> TestResult {
    let a = Analyzer::start(false)?;
    let mut ctx = tcp::connect(a.addr).await?;
    let start = SystemTime::now() - Duration::from_secs(20);
    for (i, (frequency, ppm, registers)) in [
        (2100.5, Some(12.3), [21005, 500, 123]),
        (2000.0, Some(45.6), [20000, 500, 456]),
        // No concentration: status 2 (error) tells the client not to use the zero.
        (2000.0, None, [20000, 500, 0]),
    ]
    .into_iter()
    .enumerate()
    {
        // In the past, to tell the instant of the measurement from the one of the read.
        let at = start + Duration::from_secs(i as u64);
        a.measure(frequency, ppm, at).await;
        let data = ctx.read_input_registers(0, 6).await??;
        assert_eq!(data[..3], registers);
        assert_eq!(instant(&data), unix(at));
        assert_eq!(data[5], if ppm.is_some() { 0 } else { 2 });
    }
    Ok(())
}

/// The signed register covers the levels that register 1 cannot show: a weak signal is negative in
/// dB, and a strong one exceeds 65.5 dB. Register 1 must keep its historical values.
#[tokio::test]
async fn signed_amplitude_covers_every_level() -> TestResult {
    let a = Analyzer::start(false)?;
    let mut ctx = tcp::connect(a.addr).await?;
    let start = SystemTime::now() - Duration::from_secs(10);
    for (i, (level, unsigned, signed)) in [
        (54.6, 54_600, 5460),
        (-12.34, 0, -1234),
        (80.0, 65_535, 8000),
        // Out of the signed register too: it stops at its limit instead of changing its sign.
        (400.0, 65_535, i16::MAX),
    ]
    .into_iter()
    .enumerate()
    {
        let at = start + Duration::from_secs(i as u64);
        a.measure_level(2000.0, level, Some(1.0), at).await;
        let data = ctx.read_input_registers(0, 7).await??;
        assert_eq!((data[1], data[6] as i16), (unsigned, signed), "{level} dB");
    }
    Ok(())
}

/// A frozen analyzer is an error; a new measurement clears it.
///
/// The values stay readable with their real instant: they tell when the analyzer stopped and what
/// it was measuring, which a zero would hide.
#[tokio::test]
async fn old_measurement_is_an_error() -> TestResult {
    let a = Analyzer::start(false)?;
    let mut ctx = tcp::connect(a.addr).await?;
    for (age, status) in [(31, 2), (28, 0)] {
        let at = SystemTime::now() - Duration::from_secs(age);
        a.measure(2000.0, Some(10.0), at).await;
        let data = ctx.read_input_registers(0, 6).await??;
        assert_eq!((data[2], data[5]), (100, status), "age {age} s");
        assert_eq!(instant(&data), unix(at));
    }
    Ok(())
}

/// A refused signal is an error at once, even when the next publication is an hour away.
///
/// The interval only spaces the good values out. Applied to a fault, it would show the last good
/// concentration with a normal status while the microphones are dead.
#[tokio::test]
async fn a_refused_signal_is_published_without_waiting() -> TestResult {
    let a = Analyzer::start(true)?;
    let mut ctx = tcp::connect(a.addr).await?;
    ctx.write_single_register(0, 3600).await??;
    let start = SystemTime::now() - Duration::from_secs(5);
    a.measure(2000.0, Some(10.0), start).await;
    assert_eq!(ctx.read_input_registers(2, 4).await??[3], 0);

    let fault = PeakResult::without_value(
        MeasurementStatus::SilentInput,
        start + Duration::from_secs(1),
    );
    a.state
        .write()
        .await
        .update_peak_result("peak".into(), fault);
    let data = ctx.read_input_registers(0, 7).await??;
    assert_eq!(
        (data[0], data[1], data[2], data[5], data[6]),
        (0, 0, 0, 2, 0)
    );

    a.measure(2000.0, Some(20.0), start + Duration::from_secs(2))
        .await;
    let data = ctx.read_input_registers(2, 4).await??;
    assert_eq!((data[0], data[3]), (200, 0), "back to normal at once");
    Ok(())
}

/// A leak above what a register can hold must not look like a normal measurement of 6553.5 ppm.
///
/// The register holds tenths of ppm in 16 bits. A client that ignores the status would write a
/// constant and plausible value in its records during the whole leak.
#[tokio::test]
async fn a_value_beyond_the_register_is_announced() -> TestResult {
    let a = Analyzer::start(false)?;
    let mut ctx = tcp::connect(a.addr).await?;
    let start = SystemTime::now() - Duration::from_secs(5);
    // (concentration, register, status)
    for (second, ppm, shown, status) in [
        (0, 6_500.0, 65_000, 0),
        (1, 7_000.0, u16::MAX, 1),
        (2, 6_000.0, 60_000, 0),
    ] {
        let at = start + Duration::from_secs(second);
        a.measure(2000.0, Some(ppm), at).await;
        let data = ctx.read_input_registers(2, 4).await??;
        // The first and last lines check that the status is not simply always 1.
        assert_eq!((data[0], data[3]), (shown, status), "{ppm} ppm");
    }
    Ok(())
}

/// Between a peak and its concentration, the one of the previous frame is used: no false error.
///
/// The peak finder and the concentration node store their results one after the other, about ten
/// times per second: a client reads between the two from time to time.
#[tokio::test]
async fn pending_concentration_is_not_an_error() -> TestResult {
    let a = Analyzer::start(false)?;
    a.state.write().await.update_concentration_result(
        "ppm".into(),
        ConcentrationResult {
            concentration_ppm: 7.0,
            status: Default::default(),
            source_peak_finder_id: "peak".into(),
            timestamp: SystemTime::now(),
            spectral_line_id: None,
            polynomial_coefficients: [0.0; 5],
            source_amplitude: 0.5,
            source_frequency: 2000.0,
            temperature_compensated: false,
            processing_metadata: Default::default(),
        },
    );
    a.measure(2000.0, None, SystemTime::now()).await;
    let mut ctx = tcp::connect(a.addr).await?;
    let data = ctx.read_input_registers(2, 4).await??;
    assert_eq!((data[0], data[3]), (70, 0));
    Ok(())
}

/// Registers 0 and 1: average of the latest measurements, renewed at the chosen interval.
///
/// A long interval makes the shown value old by design: the status must follow the health of the
/// analyzer, not the age of the published average.
#[tokio::test]
async fn averaging_and_interval_act_on_the_input_registers() -> TestResult {
    let a = Analyzer::start(true)?;
    let mut ctx = tcp::connect(a.addr).await?;
    ctx.write_single_register(1, 2).await??;
    let start = SystemTime::now() - Duration::from_secs(10);
    // Mean of the latest two, or of the only one.
    for (i, (ppm, mean)) in [(10.0, 100), (20.0, 150), (40.0, 300)]
        .into_iter()
        .enumerate()
    {
        a.measure(2000.0, Some(ppm), start + Duration::from_secs(i as u64))
            .await;
        // Read twice: reading must not count the same measurement again.
        for _ in 0..2 {
            assert_eq!(ctx.read_input_registers(2, 1).await??, [mean]);
        }
    }
    // One hour: the next measurement is received but not published.
    ctx.write_single_register(0, 3600).await??;
    a.measure(2000.0, Some(90.0), SystemTime::now()).await;
    let data = ctx.read_input_registers(0, 6).await??;
    assert_eq!(
        (data[2], data[5]),
        (300, 0),
        "not due yet, and not an error"
    );
    // Shortening the interval applies to the interval already running.
    ctx.write_single_register(0, 0).await??;
    a.measure(2000.0, Some(90.0), SystemTime::now()).await;
    assert_eq!(ctx.read_input_registers(2, 1).await??, [900]);
    Ok(())
}

/// Values from before an interruption are not averaged with the new ones.
///
/// With the longest interval, the test also checks that the first value after the interruption is
/// published at once: otherwise the error would last up to one hour more.
#[tokio::test]
async fn interruption_restarts_the_average() -> TestResult {
    let a = Analyzer::start(true)?;
    let mut ctx = tcp::connect(a.addr).await?;
    ctx.write_multiple_registers(0, &[3600, 10]).await??;
    let now = SystemTime::now();
    a.measure(2000.0, Some(10.0), now - Duration::from_secs(60))
        .await;
    assert_eq!(ctx.read_input_registers(5, 1).await??, [2]);
    a.measure(2000.0, Some(50.0), now).await;
    let data = ctx.read_input_registers(0, 6).await??;
    assert_eq!((data[2], data[5]), (500, 0));
    Ok(())
}

/// Registers 2 and 3 show and change the configuration watched by the processing graph.
///
/// The configuration is the only copy of these two settings. A second one in the server could
/// show a value that the graph does not use, which was the defect of the first version.
#[tokio::test]
async fn gain_and_smoothing_reach_the_configuration() -> TestResult {
    let a = Analyzer::start(true)?;
    let mut ctx = tcp::connect(a.addr).await?;
    assert_eq!(ctx.read_holding_registers(0, 4).await??, [0, 1, 6, 50]);
    // Negative gain, in two's complement.
    let block = [5, 4, -12i16 as u16, 80];
    ctx.write_multiple_registers(0, &block).await??;
    assert_eq!(a.parameter(1, "gain_db").await, Some(-12.0));
    assert_eq!(a.parameter(0, "gain_db").await, Some(40.0));
    assert_eq!(a.parameter(3, "smoothing_factor").await, Some(0.8));
    // The table belongs to the analyzer: another client sees it, also after the first has left.
    ctx.disconnect().await?;
    let mut later = tcp::connect(a.addr).await?;
    assert_eq!(later.read_holding_registers(0, 4).await??, block);
    // A change made elsewhere (web interface, file) is shown too.
    a.config.write().await.processing.default_graph.nodes[1].parameters = json!({"gain_db": 3.0});
    assert_eq!(later.read_holding_registers(2, 1).await??, [3]);
    Ok(())
}

/// A refused write changes nothing, even when a part of it is valid.
///
/// Each block has one value just outside its range, the others being valid and different from the
/// current ones: a partial write would be visible in the final read.
#[tokio::test]
async fn refused_writes_change_nothing() -> TestResult {
    let a = Analyzer::start(true)?;
    let mut ctx = tcp::connect(a.addr).await?;
    for values in [
        [3601, 5, 7, 60],
        [5, 0, 7, 60],
        [5, 101, 7, 60],
        [5, 5, 61, 60],
        [5, 5, -61i16 as u16, 60],
        [5, 5, 7, 100],
    ] {
        let res = ctx.write_multiple_registers(0, &values).await?;
        assert_eq!(res, Err(ExceptionCode::IllegalDataValue), "{values:?}");
    }
    // Registers 2 and 3 exist, 4 does not.
    let res = ctx.write_multiple_registers(2, &[7, 8, 9]).await?;
    assert_eq!(res, Err(ExceptionCode::IllegalDataAddress));
    // Address + count exceeds 16 bits: it must neither wrap to register 0 nor stop the server.
    let res = ctx.read_holding_registers(65535, 3).await?;
    assert_eq!(res, Err(ExceptionCode::IllegalDataAddress));
    assert_eq!(ctx.read_holding_registers(0, 4).await??, [0, 1, 6, 50]);
    assert_eq!(a.parameter(1, "gain_db").await, Some(6.0));
    Ok(())
}

/// Writes are refused by default: Modbus has no authentication.
///
/// The default of the application is used, not a constant of the test, so that a change of this
/// default cannot go unnoticed. Reading stays allowed.
#[tokio::test]
async fn writes_need_the_configuration() -> TestResult {
    let write_enabled = Config::default().modbus.write_enabled;
    let a = Analyzer::start(write_enabled)?;
    let mut ctx = tcp::connect(a.addr).await?;
    let res = ctx.write_single_register(2, 10).await?;
    assert_eq!(res, Err(ExceptionCode::IllegalFunction));
    assert_eq!(ctx.read_holding_registers(0, 4).await??, [0, 1, 6, 50]);
    Ok(())
}

/// Without a gain node a gain would have no effect: it is refused instead of being displayed.
///
/// Supervision systems often write a whole block to change one register. This must work on an
/// analyzer without a gain node, as long as the gain is left at its displayed value.
#[tokio::test]
async fn setting_without_its_node_is_refused() -> TestResult {
    let mut config = Config::default();
    config.processing.default_graph.nodes.clear();
    let a = Analyzer::with_config(config, true)?;
    let mut ctx = tcp::connect(a.addr).await?;
    for (register, value) in [(2, 6), (3, 10)] {
        let res = ctx.write_single_register(register, value).await?;
        assert_eq!(res, Err(ExceptionCode::IllegalDataValue));
    }
    // Writing the whole block remains possible when these two do not change.
    ctx.write_multiple_registers(0, &[2, 3, 0, 70]).await??;
    assert_eq!(ctx.read_holding_registers(0, 4).await??, [2, 3, 0, 70]);
    Ok(())
}

/// Requests outside the map get the exception of the standard, and the server keeps serving.
///
/// There are no coils here. The client gets "illegal function", not a closed connection that it
/// would take for a network fault.
#[tokio::test]
async fn unknown_registers_and_functions_are_refused() -> TestResult {
    let a = Analyzer::start(true)?;
    let mut ctx = tcp::connect(a.addr).await?;
    let res = ctx.read_input_registers(100, 1).await?;
    assert_eq!(res, Err(ExceptionCode::IllegalDataAddress));
    let res = ctx.read_coils(0, 1).await?;
    assert_eq!(res, Err(ExceptionCode::IllegalFunction));
    let res = ctx.write_single_coil(0, true).await?;
    assert_eq!(res, Err(ExceptionCode::IllegalFunction));
    assert_eq!(ctx.read_input_registers(5, 1).await??, [2], "still serving");
    Ok(())
}

/// The daemon joins the listener thread at shutdown: it must end quickly and free the port.
///
/// A port still open would prevent the restart of the application.
#[tokio::test]
async fn server_stops_on_request() -> TestResult {
    let stop = Arc::new(AtomicBool::new(false));
    let model = Arc::new(PhotoacousticModbusServer::new(
        Default::default(),
        Default::default(),
        false,
    ));
    let (addr, thread) = analyzer_modbus::tcp::start("127.0.0.1:0", model, stop.clone())?;
    stop.store(true, Ordering::Relaxed);
    let joined = tokio::task::spawn_blocking(move || thread.join().is_ok());
    assert!(tokio::time::timeout(Duration::from_secs(2), joined).await??);
    assert!(tcp::connect(addr).await.is_err(), "port still open");
    Ok(())
}

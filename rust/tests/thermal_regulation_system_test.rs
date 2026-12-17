// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Thermal regulation system on the simulated (mock) I2C thermal bus: shared state
//! bookkeeping, the regulation daemon's lifecycle and live reconfiguration, and the
//! driver factory. The cell temperature is held by a PID loop, so the properties checked
//! here are the safe ones: bounded history, refusal of unknown regulators, clean stop.

use rust_photoacoustic::config::thermal_regulation::{I2CBusType, ThermalRegulationConfig};
use rust_photoacoustic::config::Config;
use rust_photoacoustic::thermal_regulation::daemon::ThermalRegulationSystemDaemon;
use rust_photoacoustic::thermal_regulation::shared_state::{
    create_shared_thermal_state, CurrentPidParams, PidComponents, RegulatorStatus,
    SharedThermalRegulationState, MAX_HISTORY_SIZE,
};
use rust_photoacoustic::thermal_regulation::{
    create_thermal_regulation_driver, PidController, ThermalController,
};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const MOCK_REGULATOR: &str = "mock_cell_temperature";

/// Thermal configuration of the example file, limited to the simulated regulator so that no
/// real I2C hardware is touched.
fn mock_thermal_config() -> ThermalRegulationConfig {
    let example =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("config.example.yaml"))
            .unwrap()
            // Git may check the file out with CRLF line endings (Windows): the markers use \n.
            .replace("\r\n", "\n");
    let marker = "# Enable thermal regulation system\n  enabled: false";
    assert!(example.contains(marker), "example config layout changed");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    std::fs::write(
        &path,
        example.replace(
            marker,
            "# Enable thermal regulation system\n  enabled: true",
        ),
    )
    .unwrap();
    let mut thermal = Config::from_file(&path).unwrap().thermal_regulation;
    thermal.regulators.retain(|r| r.id == MOCK_REGULATOR);
    // Keep only the bus of that regulator: the example also declares a native I2C bus, which
    // (rightly) fails to open on a machine without that hardware.
    let used: Vec<String> = thermal
        .regulators
        .iter()
        .map(|r| r.i2c_bus.clone())
        .collect();
    thermal.i2c_buses.retain(|name, _| used.contains(name));
    assert_eq!(
        thermal.regulators.len(),
        1,
        "the mock regulator exists in the example"
    );
    thermal
}

fn pid_params() -> CurrentPidParams {
    CurrentPidParams {
        kp: 1.0,
        ki: 0.1,
        kd: 0.01,
        setpoint_celsius: 25.0,
        output_min: -100.0,
        output_max: 100.0,
    }
}

fn components(error: f64) -> PidComponents {
    PidComponents {
        proportional: error,
        integral: 0.0,
        derivative: 0.0,
        error,
    }
}

#[test]
fn shared_state_tracks_regulators_history_and_status() {
    let mut s = SharedThermalRegulationState::new();
    assert!(s.get_regulator_ids().is_empty());
    s.initialize_regulator("r1".into(), "Regulator 1".into(), pid_params())
        .unwrap();
    s.initialize_regulator("r2".into(), "Regulator 2".into(), pid_params())
        .unwrap();
    let mut ids = s.get_regulator_ids();
    ids.sort();
    assert_eq!(ids, ["r1", "r2"]);

    for i in 0..5 {
        s.update_regulator_data(
            "r1",
            20.0 + i as f64,
            10.0,
            25.0,
            components(5.0 - i as f64),
        )
        .unwrap();
    }
    let recent = s.get_recent_data("r1", 3).unwrap();
    assert_eq!(recent.len(), 3);
    assert_eq!(
        recent.last().unwrap().temperature_celsius,
        24.0,
        "most recent kept"
    );
    assert_eq!(s.get_recent_data("r1", 100).unwrap().len(), 5);
    assert!(s.get_recent_data("ghost", 3).is_none());
    assert!(matches!(
        s.get_regulator_history("r1").unwrap().status,
        RegulatorStatus::Running
    ));

    s.update_regulator_status(
        "r2",
        RegulatorStatus::Error {
            message: "boom".into(),
        },
    )
    .unwrap();
    let statuses = s.get_all_regulator_status();
    assert!(matches!(statuses["r2"].0, RegulatorStatus::Error { .. }));
    let mut changed = pid_params();
    changed.kp = 9.0;
    s.update_regulator_pid_params("r1", changed).unwrap();
    assert_eq!(
        s.get_regulator_history("r1").unwrap().current_pid_params.kp,
        9.0
    );
    let _ = s.get_system_status();

    // Unknown regulators are refused, never silently created.
    assert!(s
        .update_regulator_data("ghost", 1.0, 1.0, 1.0, components(0.0))
        .is_err());
    assert!(s
        .update_regulator_status("ghost", RegulatorStatus::Stopped)
        .is_err());
    assert!(s
        .update_regulator_pid_params("ghost", pid_params())
        .is_err());
    s.remove_regulator("r2").unwrap();
    assert!(s.remove_regulator("r2").is_err());
    assert_eq!(s.get_regulator_ids(), ["r1"]);
}

#[test]
fn shared_state_history_is_bounded() {
    let mut s = SharedThermalRegulationState::new();
    s.initialize_regulator("r".into(), "R".into(), pid_params())
        .unwrap();
    let total = MAX_HISTORY_SIZE + 10;
    for i in 0..total {
        s.update_regulator_data("r", i as f64, 0.0, 25.0, components(0.0))
            .unwrap();
    }
    assert_eq!(
        s.get_regulator_history("r").unwrap().history.len(),
        MAX_HISTORY_SIZE,
        "history must not grow without bound"
    );
    assert_eq!(
        s.get_recent_data("r", 1).unwrap()[0].temperature_celsius,
        (total - 1) as f64,
        "the newest sample survives"
    );
}

#[test]
fn legacy_pid_controller_clamps_its_output() {
    let mut pid = PidController::new(10.0, 0.0, 0.0, -50.0, 50.0);
    assert_eq!(pid.update(100.0, 0.0, 1.0), 50.0, "clamped to the maximum");
    assert_eq!(pid.update(0.0, 100.0, 1.0), -50.0, "clamped to the minimum");
    pid.reset();
    let cfg = mock_thermal_config();
    let mut controller = ThermalController::new(&cfg.regulators[0]).unwrap();
    controller.set_target(30.0);
    let out = controller.update(20.0, 1.0);
    assert!(out.is_finite());
}

#[test]
fn legacy_pid_controller_never_outputs_nan_for_a_zero_time_step() {
    // dt == 0 divides the derivative term by zero; a NaN would reach the heater driver.
    let mut pid = PidController::new(1.0, 0.1, 0.5, -100.0, 100.0);
    pid.update(25.0, 20.0, 1.0);
    // Same error again with dt == 0: the derivative term is 0/0.
    let out = pid.update(25.0, 20.0, 0.0);
    assert!(out.is_finite(), "output must stay finite, got {out}");
    assert!((-100.0..=100.0).contains(&out));
}

#[tokio::test]
async fn driver_factory_builds_the_mock_driver_and_reads_a_temperature() {
    let cfg = mock_thermal_config();
    let regulator = &cfg.regulators[0];
    let bus = cfg
        .i2c_buses
        .get(&regulator.i2c_bus)
        .expect("bus of the regulator");
    assert!(matches!(bus.bus_type, I2CBusType::Mock));
    let mut driver = create_thermal_regulation_driver(bus, regulator).unwrap();
    driver.initialize().await.unwrap();
    let t = driver.read_temperature().await.unwrap();
    assert!(
        t.is_finite() && t > -50.0 && t < 150.0,
        "plausible temperature, got {t}"
    );
    driver.apply_control_output(20.0).await.unwrap();
    assert_eq!(driver.get_current_control_output(), 20.0);
    assert!(!driver.get_status().await.unwrap().is_empty());
}

#[tokio::test]
async fn daemon_regulates_the_mock_cell_and_stops_cleanly() {
    let cfg = mock_thermal_config();
    let shared = create_shared_thermal_state();
    let running = Arc::new(AtomicBool::new(true));
    let mut daemon = ThermalRegulationSystemDaemon::new(cfg, shared.clone(), running.clone());
    daemon.start().await.unwrap();

    // Wait (bounded) for the first regulation cycles to be recorded.
    let mut samples = 0;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        samples = shared
            .read()
            .await
            .get_recent_data(MOCK_REGULATOR, 100)
            .map(|d| d.len())
            .unwrap_or(0);
        if samples >= 2 {
            break;
        }
    }
    assert!(
        samples >= 2,
        "the daemon must have recorded regulation samples"
    );

    // Live reconfiguration, then refusal of an unknown regulator.
    daemon
        .update_regulator_pid_parameters(MOCK_REGULATOR, 2.0, 0.2, 0.02)
        .await
        .unwrap();
    daemon
        .update_regulator_setpoint(MOCK_REGULATOR, 30.0)
        .await
        .unwrap();
    assert!(daemon
        .update_regulator_pid_parameters("ghost", 1.0, 0.0, 0.0)
        .await
        .is_err());
    assert!(daemon
        .update_regulator_setpoint("ghost", 30.0)
        .await
        .is_err());
    tokio::time::sleep(Duration::from_millis(1200)).await;
    {
        let state = shared.read().await;
        let p = &state
            .get_regulator_history(MOCK_REGULATOR)
            .unwrap()
            .current_pid_params;
        assert_eq!(
            (p.kp, p.setpoint_celsius),
            (2.0, 30.0),
            "reconfiguration reached the loop"
        );
    }
    assert!(Arc::ptr_eq(daemon.get_shared_state(), &shared));

    running.store(false, Ordering::SeqCst);
    daemon.stop().await.unwrap();
}

#[tokio::test]
async fn legacy_manager_builds_from_a_mock_bus_and_starts_and_stops() {
    use rust_photoacoustic::thermal_regulation::ThermalRegulationManager;
    let cfg = mock_thermal_config();
    let mut manager = ThermalRegulationManager::new(cfg).expect("mock bus is always available");
    manager.start().await.unwrap();
    manager.stop().await.unwrap();
}

#[tokio::test]
async fn missing_hardware_buses_are_reported_as_errors_not_panics() {
    use rust_photoacoustic::thermal_regulation::ThermalRegulationManager;
    let cfg = mock_thermal_config();
    let regulator = cfg.regulators[0].clone();
    let mock_bus = cfg.i2c_buses.get(&regulator.i2c_bus).unwrap().clone();

    // A native I2C device node that does not exist, and a CP2112 USB bridge that is not plugged.
    for bus_type in [I2CBusType::Native, I2CBusType::Cp2112] {
        let bus_type_name = format!("{bus_type:?}");
        let mut bus = mock_bus.clone();
        bus.bus_type = bus_type;
        bus.device = "/dev/no-such-i2c-device".into();
        // The hardware may be opened when the driver is created, when it is initialised or
        // at the first read; an absent bus must surface as an error at the latest there.
        // KNOWN GAP: the native I2C driver (Raspberry Pi bus) is a stub whose read/write
        // always return "Native I2C driver not yet implemented", so for `Native` the error
        // only appears at the first temperature read.
        let failed = match create_thermal_regulation_driver(&bus, &regulator) {
            Err(_) => true,
            Ok(mut driver) => {
                driver.initialize().await.is_err() || driver.read_temperature().await.is_err()
            }
        };
        assert!(
            failed,
            "{bus_type_name}: a driver for an absent bus must fail"
        );
        let mut broken = cfg.clone();
        broken.i2c_buses.insert(regulator.i2c_bus.clone(), bus);
        // Building the legacy manager may or may not open the bus; it must not panic.
        let _ = ThermalRegulationManager::new(broken);
    }
}

#[tokio::test]
async fn native_bus_driver_never_reports_success_without_a_real_bus() {
    use rust_photoacoustic::thermal_regulation::drivers::NativeI2CDriver;
    use rust_photoacoustic::thermal_regulation::I2CBusDriver;

    // No such device: opening fails, with the path in the message.
    let err = NativeI2CDriver::new("/dev/no-such-i2c-device")
        .err()
        .expect("must fail");
    assert!(err.to_string().contains("no-such-i2c-device"), "{err}");

    // A regular file can be opened on Linux but is not an I2C bus: the kernel refuses every
    // transaction, which must surface as an error (not as invented data). On other systems
    // the native bus does not exist and opening already fails.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("not-a-bus");
    std::fs::write(&file, b"x").unwrap();
    if let Ok(mut driver) = NativeI2CDriver::new(file.to_str().unwrap()) {
        assert_eq!(driver.device_path(), file.to_str().unwrap());
        assert!(driver.read(0x48, 0, 2).await.is_err());
        assert!(driver.write(0x48, 0, &[1, 2]).await.is_err());
        assert!(!driver.device_present(0x48).await.unwrap_or(false));
    }
}

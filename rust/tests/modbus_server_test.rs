// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! Tests for the PhotoacousticModbusServer implementation
//!
//! These tests validate the Modbus server functionality by starting a server
//! instance and connecting to it via a Modbus client. Various Modbus operations
//! are tested including reading input registers, reading holding registers,
//! writing to holding registers, and testing error conditions.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio_modbus::prelude::*;

use rust_photoacoustic::modbus::PhotoacousticModbusServer;
use rust_photoacoustic::processing::computing_nodes::{ComputingSharedData, PeakResult};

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
    // The listener is bound on return: no delay is needed before connecting.
    let (addr, _thread) = analyzer_modbus::tcp::start("127.0.0.1:0", Arc::new(model), stop)?;
    Ok((addr, guard))
}

/// Server with the default register values.
async fn start_test_server() -> Result<(SocketAddr, ServerGuard), Box<dyn std::error::Error>> {
    Ok(serve(PhotoacousticModbusServer::new())?)
}

/// The register table belongs to the analyzer, not to a connection: a value written by one
/// client is read by another, also after the first one has left.
#[tokio::test]
async fn written_values_outlive_the_connection() -> Result<(), Box<dyn std::error::Error>> {
    let (addr, _guard) = start_test_server().await?;
    let mut writer = tcp::connect(addr).await?;
    let mut other = tcp::connect(addr).await?;
    writer.write_single_register(0, 60).await??;
    assert_eq!(other.read_holding_registers(0, 1).await??, [60]);
    writer.disconnect().await?;
    let mut later = tcp::connect(addr).await?;
    assert_eq!(later.read_holding_registers(0, 1).await??, [60]);
    Ok(())
}

/// Requests outside the map are refused as a whole: no value of a refused write is applied, and
/// an address near 65535 neither wraps to register 0 nor stops the server.
#[tokio::test]
async fn refused_requests_change_nothing() -> Result<(), Box<dyn std::error::Error>> {
    let (addr, _guard) = start_test_server().await?;
    let mut ctx = tcp::connect(addr).await?;
    // Registers 2 and 3 exist, 4 does not.
    let res = ctx.write_multiple_registers(2, &[7, 8, 9]).await?;
    assert_eq!(res, Err(ExceptionCode::IllegalDataAddress));
    assert_eq!(ctx.read_holding_registers(0, 4).await??, [10, 20, 30, 40]);
    let res = ctx.read_holding_registers(65535, 3).await?;
    assert_eq!(res, Err(ExceptionCode::IllegalDataAddress));
    // Coils do not exist, neither for reading nor for writing.
    let res = ctx.write_single_coil(0, true).await?;
    assert_eq!(res, Err(ExceptionCode::IllegalFunction));
    assert_eq!(ctx.read_input_registers(5, 1).await??, [0], "still serving");
    Ok(())
}

/// Every read of the input registers shows the latest measurement, on an open connection.
#[tokio::test]
async fn input_registers_follow_the_measurement() -> Result<(), Box<dyn std::error::Error>> {
    let state = Arc::new(tokio::sync::RwLock::new(ComputingSharedData::default()));
    let (addr, _guard) = serve(PhotoacousticModbusServer::with_computing_state(&state))?;
    let mut ctx = tcp::connect(addr).await?;
    for (frequency, ppm, registers) in [
        (2100.5, Some(12.3), [21005, 500, 123]),
        (2000.0, Some(45.6), [20000, 500, 456]),
        // No concentration: status 2 (error) tells the client not to use the zero.
        (2000.0, None, [20000, 500, 0]),
    ] {
        state.write().await.update_peak_result(
            "peak".into(),
            PeakResult {
                frequency,
                amplitude: 0.5,
                concentration_ppm: ppm,
                timestamp: std::time::SystemTime::now(),
                coherence_score: 1.0,
                processing_metadata: Default::default(),
            },
        );
        let data = ctx.read_input_registers(0, 6).await??;
        assert_eq!(data[..3], registers);
        assert_eq!(data[5], if ppm.is_some() { 0 } else { 2 });
    }
    Ok(())
}

/// The daemon joins the listener thread at shutdown: it must end quickly and free the port.
#[tokio::test]
async fn server_stops_on_request() -> Result<(), Box<dyn std::error::Error>> {
    let stop = Arc::new(AtomicBool::new(false));
    let model = Arc::new(PhotoacousticModbusServer::new());
    let (addr, thread) = analyzer_modbus::tcp::start("127.0.0.1:0", model, stop.clone())?;
    stop.store(true, Ordering::Relaxed);
    let joined = tokio::task::spawn_blocking(move || thread.join().is_ok());
    assert!(tokio::time::timeout(Duration::from_secs(2), joined).await??);
    assert!(tcp::connect(addr).await.is_err(), "port still open");
    Ok(())
}

#[tokio::test]
async fn test_read_input_registers() -> Result<(), Box<dyn std::error::Error>> {
    let (socket_addr, _server_handle) = start_test_server().await?;

    // Connect a client to the server
    let mut ctx = tcp::connect(socket_addr).await?;

    // From our implementation in modbus_server.rs, we know input registers 0 and 1 contain test values
    let data = ctx.read_input_registers(0, 6).await??;

    // The default values with scaling
    assert_eq!(data.len(), 6);
    assert_eq!(data[0], 1234 * 10); // Frequency scaled by 10
    assert_eq!(data[1], 5678); // Amplitude scaled by 1000
    assert_eq!(data[2], 1000 * 10); // Concentration scaled by 10
    assert_eq!(data[5], 0); // Status code should be 0 (normal)

    // Clean up
    ctx.disconnect().await?;

    Ok(())
}

#[tokio::test]
async fn test_read_holding_registers() -> Result<(), Box<dyn std::error::Error>> {
    let (socket_addr, _server_handle) = start_test_server().await?;

    // Connect a client to the server
    let mut ctx = tcp::connect(socket_addr).await?;

    // From our implementation, we know holding registers 0-3 contain test values
    let data = ctx.read_holding_registers(0, 4).await??;

    // The default values should be 10, 20, 30, 40
    assert_eq!(data.len(), 4);
    assert_eq!(data[0], 10);
    assert_eq!(data[1], 20);
    assert_eq!(data[2], 30);
    assert_eq!(data[3], 40);

    // Clean up
    ctx.disconnect().await?;

    Ok(())
}

#[tokio::test]
async fn test_write_single_register() -> Result<(), Box<dyn std::error::Error>> {
    let (socket_addr, _server_handle) = start_test_server().await?;

    // Connect a client to the server
    let mut ctx = tcp::connect(socket_addr).await?;

    // Write a value to holding register 2
    ctx.write_single_register(2, 999).await??;

    // Read back the value to verify it was written
    let data = ctx.read_holding_registers(2, 1).await??;

    // The value should be updated to 999
    assert_eq!(data.len(), 1);
    assert_eq!(data[0], 999);

    // Clean up
    ctx.disconnect().await?;

    Ok(())
}

#[tokio::test]
async fn test_write_multiple_registers() -> Result<(), Box<dyn std::error::Error>> {
    let (socket_addr, _server_handle) = start_test_server().await?;

    // Connect a client to the server
    let mut ctx = tcp::connect(socket_addr).await?;

    // Write multiple values to holding registers
    let values = vec![101, 202, 303];
    ctx.write_multiple_registers(1, &values).await??;

    // Read back the values to verify they were written
    let data = ctx.read_holding_registers(1, 3).await??;

    // The values should be updated
    assert_eq!(data.len(), 3);
    assert_eq!(data[0], 101);
    assert_eq!(data[1], 202);
    assert_eq!(data[2], 303);

    // Clean up
    ctx.disconnect().await?;

    Ok(())
}

#[tokio::test]
async fn test_invalid_register_address() -> Result<(), Box<dyn std::error::Error>> {
    let (socket_addr, _server_handle) = start_test_server().await?;

    // Connect a client to the server
    let mut ctx = tcp::connect(socket_addr).await?;

    // Try to read from an invalid register address
    let result = ctx.read_input_registers(100, 1).await?;

    // We expect an IllegalDataAddress exception
    assert!(result.is_err());
    if let Err(error) = result {
        assert_eq!(error.to_string(), "Illegal data address");
    }

    // Clean up
    ctx.disconnect().await?;

    Ok(())
}

#[tokio::test]
async fn test_unsupported_function() -> Result<(), Box<dyn std::error::Error>> {
    let (socket_addr, _server_handle) = start_test_server().await?;

    // Connect a client to the server
    let mut ctx = tcp::connect(socket_addr).await?;

    // Try to read coils which is not supported in our implementation
    let result = ctx.read_coils(0, 1).await?;

    // We expect an IllegalFunction exception
    assert!(result.is_err());
    if let Err(error) = result {
        assert_eq!(error.to_string(), "Illegal function");
    }

    // Clean up
    ctx.disconnect().await?;

    Ok(())
}

#[tokio::test]
async fn test_real_world_scenario() -> Result<(), Box<dyn std::error::Error>> {
    let (socket_addr, _server_handle) = start_test_server().await?;

    // Connect a client to the server
    let mut ctx = tcp::connect(socket_addr).await?;

    // In a real-world scenario, we might write sensor values to input registers
    // and configuration parameters to holding registers

    // First, read the current values
    let initial_input = ctx.read_input_registers(0, 2).await??;
    let initial_holding = ctx.read_holding_registers(0, 4).await??;

    // Verify initial values
    assert_eq!(initial_input[0], 12340); // Input register 0 contains frequency x 10 for 0.1 Hz resolution
    assert_eq!(initial_input[1], 5678); // Input register 1 contains amplitude

    assert_eq!(initial_holding[0], 10); // Holding register 0 contains some config parameter
    assert_eq!(initial_holding[1], 20); // Holding register 1 contains another config

    // Simulate updating a configuration (e.g., changing sampling interval)
    ctx.write_single_register(0, 50).await??; // Change config to 50

    // Read back to verify the change
    let updated_holding = ctx.read_holding_registers(0, 1).await??;
    assert_eq!(updated_holding[0], 50);

    // In a real implementation, this might trigger some action in the server
    // such as changing the sampling rate of the photoacoustic sensor

    // Clean up
    ctx.disconnect().await?;

    Ok(())
}

// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! The development proxy that forwards web-client requests to a running Vite server.
//!
//! The proxy is switched on by the `EXTERNAL_WEB_CLIENT` environment variable, which is
//! process-global: this file holds a single test that changes it step by step, so no other
//! test in the process can observe it half-way.

use rust_photoacoustic::visualization::request_guard::RawQueryString;
use rust_photoacoustic::visualization::vite_dev_proxy::{
    get_vite_dev_routes, is_vite_development_enabled, proxy_to_vite_dev_server, webclient_at_fs,
    webclient_at_vite, webclient_node_modules_vite, webclient_vite_special, websocket_proxy,
};
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Minimal HTTP server answering every request with `body` and records the request lines.
async fn fake_vite(body: &'static str, seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).to_string();
                if let Some(line) = request.lines().next() {
                    seen.lock().unwrap().push(line.to_string());
                }
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/javascript\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    port
}

#[tokio::test]
async fn proxy_forwards_to_the_vite_server_only_when_enabled() {
    // 1. Disabled by default: nothing is proxied.
    std::env::remove_var("EXTERNAL_WEB_CLIENT");
    assert!(!is_vite_development_enabled());
    assert!(
        proxy_to_vite_dev_server(PathBuf::from("src/main.tsx"), RawQueryString(String::new()))
            .await
            .is_none()
    );
    assert!(websocket_proxy().await.is_none());
    assert!(
        webclient_at_vite(PathBuf::from("a"), RawQueryString(String::new()))
            .await
            .is_none()
    );

    // 2. Enabled but the Vite server is not running: the failure is reported as "no content".
    std::env::set_var("EXTERNAL_WEB_CLIENT", "http://127.0.0.1:1");
    assert!(is_vite_development_enabled());
    assert!(
        proxy_to_vite_dev_server(PathBuf::from("x.js"), RawQueryString(String::new()))
            .await
            .is_none()
    );
    assert!(websocket_proxy().await.is_none());
    assert!(
        webclient_at_fs(PathBuf::from("a"), RawQueryString(String::new()))
            .await
            .is_none()
    );

    // 3. Enabled with a live server: content, content type and query string are forwarded.
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let port = fake_vite("console.log('hi')", seen.clone()).await;
    std::env::set_var("EXTERNAL_WEB_CLIENT", format!("http://127.0.0.1:{port}"));

    let page = proxy_to_vite_dev_server(
        PathBuf::from("src/main.tsx"),
        RawQueryString("t=123".to_string()),
    )
    .await
    .expect("proxied");
    assert_eq!(page.0, b"console.log('hi')");
    assert_eq!(
        page.1.to_string(),
        "application/javascript",
        "the upstream content type is kept"
    );

    assert!(websocket_proxy().await.is_some());
    assert!(
        webclient_at_vite(PathBuf::from("env.mjs"), RawQueryString(String::new()))
            .await
            .is_some()
    );
    assert!(
        webclient_at_fs(PathBuf::from("a/b.ts"), RawQueryString(String::new()))
            .await
            .is_some()
    );
    assert!(
        webclient_vite_special(PathBuf::from("deps/x.js"), RawQueryString(String::new()))
            .await
            .is_some()
    );
    assert!(
        webclient_node_modules_vite(PathBuf::from("deps/y.js"), RawQueryString("v=1".into()))
            .await
            .is_some()
    );

    let requests = seen.lock().unwrap().clone();
    assert!(
        requests
            .iter()
            .any(|r| r.contains("GET /client/src/main.tsx?t=123")),
        "{requests:?}"
    );
    assert!(
        requests.iter().any(|r| r.contains("/client/@vite/client")),
        "{requests:?}"
    );
    assert!(
        requests.iter().any(|r| r.contains("/client/@fs/a/b.ts")),
        "{requests:?}"
    );
    assert!(
        requests
            .iter()
            .any(|r| r.contains("/client/.vite/deps/x.js")),
        "{requests:?}"
    );
    assert!(
        requests
            .iter()
            .any(|r| r.contains("/client/node_modules/.vite/deps/y.js?v=1")),
        "{requests:?}"
    );

    assert_eq!(get_vite_dev_routes().len(), 5);
    std::env::remove_var("EXTERNAL_WEB_CLIENT");
}

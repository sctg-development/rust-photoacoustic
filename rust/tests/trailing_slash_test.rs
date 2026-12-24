// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Addresses with and without a final slash
//!
//! Rocket 0.6 treats `/client` and `/client/` as two addresses, and the compiler does not tell it.
//! Bookmarks and programs written before must still find their page.

use rocket::http::Status;
use rocket::local::asynchronous::Client;
use rust_photoacoustic::{config::Config, visualization::server::build_rocket};
use std::sync::Arc;
use tokio::sync::RwLock;

/// Each address gives the same answer with and without its final slash.
#[tokio::test]
async fn a_final_slash_changes_nothing() {
    let config = Config::default();
    let figment = rocket::Config::figment()
        .merge(("log_level", "off"))
        .merge(("secret_key", config.visualization.session_secret.clone()));
    let config = Arc::new(RwLock::new(config));
    let rocket = build_rocket(figment, config, None, None, None, None, None).await;
    let client = Client::untracked(rocket).await.expect("the server starts");

    // The web console, the documentation (which redirects) and a protected page: a route with
    // several segments, one mounted on a base, and a plain one follow three different rules.
    for (address, expected) in [
        ("/client", Status::Ok),
        ("/api/doc", Status::SeeOther),
        ("/api/profile", Status::Unauthorized),
    ] {
        let plain = client.get(address).dispatch().await.status();
        let slash = client.get(format!("{address}/")).dispatch().await.status();
        assert_eq!((plain, slash), (expected, expected), "{address}");
    }
}

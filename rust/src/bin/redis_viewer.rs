// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Redis Data Viewer
//!
//! A simple CLI tool to view and monitor data stored in Redis by the photoacoustic system.
//! Supports both key-value inspection and pub/sub monitoring.
//!
//! ```text
//! redis_viewer --help                    # all the options
//! redis_viewer                           # the keys of this computer, once
//! ```
//!
//! The address can contain a user and a password. Prefer a user of Redis that can only read: the
//! command line of a program is visible to the other users of the computer.

use anyhow::Result;
use clap::{Arg, Command};
use futures::StreamExt;
use redis::{AsyncCommands, Client};
use serde_json::Value;
use std::collections::HashMap;

/// Show what the analyzer writes in Redis: its keys, or its messages
///
/// This tool only reads. It helps to check the output of the analyzer without writing a program.
///
/// ### Errors
///
/// Returns an error if the address is wrong, or if the server refuses the connection.
#[tokio::main]
async fn main() -> Result<()> {
    // Initialize the default crypto provider for rustls (required for TLS connections)
    // An address in `rediss://` needs encryption, and the library refuses to choose a provider by
    // itself when two of them are compiled in the program.
    if rustls::crypto::ring::default_provider()
        .install_default()
        .is_err()
    {
        // If ring fails, try to use any available provider
        if let Err(_) = rustls::crypto::aws_lc_rs::default_provider().install_default() {
            eprintln!("Warning: Failed to install any crypto provider for rustls");
        }
    }

    env_logger::init();

    // Everything has a default value: without any option, the tool shows the keys that the analyzer
    // writes on the same computer.
    let matches = Command::new("redis-viewer")
        .version("1.0")
        .about("View and monitor Redis data from photoacoustic system")
        .arg(
            Arg::new("connection")
                .long("connection-string")
                .short('c')
                .value_name("URL")
                .help("Redis connection string")
                .default_value("redis://localhost:6379")
                .required(false),
        )
        .arg(
            Arg::new("mode")
                .long("mode")
                .short('m')
                .value_name("MODE")
                .help("Operation mode: keys or subscribe")
                .value_parser(["keys", "subscribe"])
                .default_value("keys")
                .required(false),
        )
        .arg(
            Arg::new("pattern")
                .long("pattern")
                .short('p')
                .value_name("PATTERN")
                .help("Key pattern to search (for keys mode) or channel to subscribe (for subscribe mode)")
                .default_value("photoacoustic*")
                .required(false),
        )
        .arg(
            Arg::new("channel")
                .long("channel")
                .value_name("CHANNEL")
                .help("Redis channel to subscribe to (for subscribe mode)")
                .required(false),
        )
        .arg(
            Arg::new("limit")
                .long("limit")
                .short('l')
                .value_name("NUMBER")
                .help("Limit number of results (for keys mode)")
                .default_value("100")
                .value_parser(clap::value_parser!(usize))
                .required(false),
        )
        .arg(
            Arg::new("watch")
                .long("watch")
                .short('w')
                .help("Watch for real-time updates (for keys mode)")
                .action(clap::ArgAction::SetTrue),
        )
        .arg(
            Arg::new("json")
                .long("json")
                .short('j')
                .help("Pretty print JSON values")
                .action(clap::ArgAction::SetTrue),
        )
        .get_matches();

    let connection_string = matches.get_one::<String>("connection").unwrap();
    let mode = matches.get_one::<String>("mode").unwrap();
    let pattern = matches.get_one::<String>("pattern").unwrap();
    let limit = *matches.get_one::<usize>("limit").unwrap();
    let watch = matches.get_flag("watch");
    let pretty_json = matches.get_flag("json");

    // The address may contain a password, which must not stay on the screen or in a log.
    let host = connection_string
        .rsplit_once('@')
        .map_or(connection_string.as_str(), |(_, host)| host);
    println!("🔗 Connecting to Redis at: {}", host);

    let client = Client::open(connection_string.clone())?;
    let mut conn = client.get_multiplexed_async_connection().await?;

    // Test connection
    // The connection is only really tested by a first command. Otherwise a wrong password would be
    // reported later, as an error on the keys.
    let _: String = redis::cmd("PING").query_async(&mut conn).await?;
    println!("✅ Connected to Redis successfully\n");

    match mode.as_str() {
        "keys" => {
            if watch {
                watch_keys(&mut conn, pattern, limit, pretty_json).await?;
            } else {
                list_keys(&mut conn, pattern, limit, pretty_json).await?;
            }
        }
        "subscribe" => {
            // The pattern is accepted as a channel, for those who only remember one option.
            let channel = matches.get_one::<String>("channel").unwrap_or(pattern);
            subscribe_channel(&client, channel).await?;
        }
        // The command line refuses any other mode before arriving here.
        _ => unreachable!(),
    }

    Ok(())
}

/// Print the keys that match a pattern, with their value
///
/// ### Parameters
///
/// * `conn` - Open connection
/// * `pattern` - Pattern in the syntax of Redis, such as `photoacoustic*`
/// * `limit` - Largest number of keys to print; the others are only counted
/// * `pretty_json` - Print JSON values on several lines
///
/// ### Errors
///
/// Returns an error if the server stops answering, or refuses a command.
async fn list_keys(
    conn: &mut redis::aio::MultiplexedConnection,
    pattern: &str,
    limit: usize,
    pretty_json: bool,
) -> Result<()> {
    println!("🔍 Searching for keys matching pattern: {}", pattern);

    // `KEYS` blocks the server while it reads all its keys. Harmless on the small database of an
    // analyzer, but this tool must not be used on a large shared server.
    let keys: Vec<String> = conn.keys(pattern).await?;
    let total_keys = keys.len();
    let keys_to_show = keys.into_iter().take(limit).collect::<Vec<_>>();

    println!(
        "📊 Found {} keys (showing first {})\n",
        total_keys,
        keys_to_show.len()
    );

    for (i, key) in keys_to_show.iter().enumerate() {
        println!("🔑 Key {}: {}", i + 1, key);

        // Get key type
        // The type decides which command can read the value: the wrong one is an error.
        let key_type: String = redis::cmd("TYPE").arg(key).query_async(conn).await?;
        println!("   Type: {}", key_type);

        // Get TTL
        // Redis answers -1 for a key that never expires and -2 for one that disappeared meanwhile.
        let ttl: i64 = conn.ttl(key).await?;
        if ttl > 0 {
            println!("   TTL: {} seconds", ttl);
        } else if ttl == -1 {
            println!("   TTL: No expiration");
        } else {
            println!("   TTL: Key does not exist or expired");
        }

        match key_type.as_str() {
            "string" => {
                let value: String = conn.get(key).await?;
                if pretty_json && (value.starts_with('{') || value.starts_with('[')) {
                    // A text that only looks like JSON is printed as it is, instead of being hidden by an error.
                    match serde_json::from_str::<Value>(&value) {
                        Ok(json_value) => {
                            println!("   Value (JSON):");
                            println!("{}", serde_json::to_string_pretty(&json_value)?);
                        }
                        Err(_) => {
                            println!("   Value: {}", value);
                        }
                    }
                } else {
                    println!("   Value: {}", value);
                }
            }
            "list" => {
                let list_len: usize = conn.llen(key).await?;
                println!("   List length: {}", list_len);
                let items: Vec<String> = conn.lrange(key, 0, 4).await?; // Show first 5 items
                for (j, item) in items.iter().enumerate() {
                    println!("   [{}]: {}", j, item);
                }
                if list_len > 5 {
                    println!("   ... and {} more items", list_len - 5);
                }
            }
            // The next types only show their first five items: a history may hold thousands.
            "set" => {
                let set_size: usize = conn.scard(key).await?;
                println!("   Set size: {}", set_size);
                let members: Vec<String> = conn.smembers(key).await?;
                for (j, member) in members.iter().take(5).enumerate() {
                    println!("   {{{}}}: {}", j, member);
                }
                if set_size > 5 {
                    println!("   ... and {} more members", set_size - 5);
                }
            }
            "hash" => {
                let hash_len: usize = conn.hlen(key).await?;
                println!("   Hash length: {}", hash_len);
                let hash: HashMap<String, String> = conn.hgetall(key).await?;
                for (j, (field, value)) in hash.iter().take(5).enumerate() {
                    println!("   {}. {}: {}", j + 1, field, value);
                }
                if hash_len > 5 {
                    println!("   ... and {} more fields", hash_len - 5);
                }
            }
            _ => {
                println!("   Unsupported key type: {}", key_type);
            }
        }

        println!(); // Empty line for readability
    }

    // Otherwise a missing key would be looked for in the analyzer, and not in this limit.
    if total_keys > limit {
        println!(
            "... and {} more keys (use --limit to see more)",
            total_keys - limit
        );
    }

    Ok(())
}

/// Print the keys again every two seconds, until Ctrl+C
///
/// ### Parameters
///
/// Same as [`list_keys`].
async fn watch_keys(
    conn: &mut redis::aio::MultiplexedConnection,
    pattern: &str,
    limit: usize,
    pretty_json: bool,
) -> Result<()> {
    println!(
        "👀 Watching keys matching pattern: {} (press Ctrl+C to stop)",
        pattern
    );
    println!("📊 Refreshing every 2 seconds...\n");

    loop {
        // Clear screen
        // Clears the screen and goes back to its corner, so that the values change in place.
        print!("\x1B[2J\x1B[1;1H");

        println!(
            "🔄 Redis Key Watcher - {} at {}",
            pattern,
            chrono::Local::now().format("%H:%M:%S")
        );
        println!("{}", "=".repeat(60));

        // The server may restart while someone is watching: the next attempt can succeed.
        if let Err(e) = list_keys(conn, pattern, limit, pretty_json).await {
            eprintln!("❌ Error reading keys: {}", e);
        }

        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

/// Print the messages of a channel as they arrive, until Ctrl+C
///
/// The messages sent before the subscription are lost: Redis does not keep them.
///
/// ### Parameters
///
/// * `client` - A subscription needs its own connection, so the client is given instead
/// * `channel` - Exact name of the channel, not a pattern
///
/// ### Errors
///
/// Returns an error if the connection fails, or if a message is not a text.
async fn subscribe_channel(client: &Client, channel: &str) -> Result<()> {
    println!("📡 Subscribing to channel: {}", channel);
    println!("💡 Waiting for messages (press Ctrl+C to stop)...\n");

    let mut pubsub = client.get_async_pubsub().await?;
    pubsub.subscribe(channel).await?;
    let mut stream = pubsub.on_message();

    let mut message_count = 0;
    while let Some(msg) = stream.next().await {
        message_count += 1;
        let channel: String = msg.get_channel_name().to_string();
        // The analyzer only sends text. Another program may use the same channel for something else.
        let payload: String = msg.get_payload()?;
        let timestamp = chrono::Local::now().format("%H:%M:%S%.3f");

        println!("📨 Message #{} at {}", message_count, timestamp);
        println!("   Channel: {}", channel);

        // Try to parse as JSON for pretty printing
        match serde_json::from_str::<Value>(&payload) {
            Ok(json_value) => {
                println!("   Payload (JSON):");
                let pretty = serde_json::to_string_pretty(&json_value)?;
                for line in pretty.lines() {
                    println!("   {}", line);
                }
            }
            Err(_) => {
                println!("   Payload: {}", payload);
            }
        }
        println!();
    }

    Ok(())
}

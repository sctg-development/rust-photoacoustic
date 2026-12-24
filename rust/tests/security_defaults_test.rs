// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v2.0 (see LICENSE.md for details).

//! Attacks that must fail against a server configured with the published values
//!
//! The project is public, so an attacker knows every default value and the whole example
//! configuration. Each test replays one attack that used to succeed:
//!
//! - signing an administrator token with the secret of the example;
//! - signing in with the default password from another computer;
//! - exchanging a stolen authorization code (PKCE was accepted but never verified);
//! - pretending to be the local computer with a header.

use std::path::Path;
use std::sync::Arc;

use oxide_auth::primitives::grant::{Extensions, Grant};
use oxide_auth::primitives::issuer::Issuer;
use rocket::http::{ContentType, Header, Status};
use rocket::local::asynchronous::Client;
use rust_photoacoustic::config::Config;
use rust_photoacoustic::visualization::auth::jwt::JwtIssuer;
use rust_photoacoustic::visualization::server::build_rocket;
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;

/// Secret written in the public example configuration.
/// Copied here on purpose: reading it from the example would follow a change of the example and
/// stop testing the value that is already published.
const PUBLIC_SECRET: &str = "my-super-secret-jwt-key-for-photoacoustic-app";
/// Verifier of a PKCE exchange, long enough for RFC 7636 (43 characters at least).
/// The attacker of these tests never knows it.
const VERIFIER: &str = "a-verifier-that-only-the-real-client-knows-0123456789";
/// Registered address of the web console: the server refuses any other one before the password.
const CALLBACK: &str = "http://localhost:8080/client/";
/// Any page protected by `admin:api`.
const PROTECTED: &str = "/api/config";

/// Start a server, listening in theory on `address`: the test client opens no real port.
async fn server(config: Config, address: &str) -> Client {
    let figment = rocket::Config::figment()
        .merge(("address", address))
        .merge(("port", 0))
        .merge(("log_level", "off"))
        .merge(("secret_key", config.visualization.session_secret.clone()));
    // Shared and locked as in the real program, where the web API changes it while running.
    let config = Arc::new(RwLock::new(config));
    let rocket = build_rocket(figment, config, None, None, None, None, None).await;
    Client::tracked(rocket).await.expect("the server starts")
}

/// Build an administrator token signed with a given HMAC secret.
fn forged_token(user: &str, secret: &str) -> String {
    let mut issuer = JwtIssuer::new(secret.as_bytes());
    issuer.add_user_claims(user, &["admin:api".to_string()]);
    let grant = Grant {
        owner_id: user.to_string(),
        client_id: "LaserSmartClient".to_string(),
        scope: "admin:api".parse().unwrap(),
        redirect_uri: CALLBACK.parse().unwrap(),
        until: chrono::Utc::now() + chrono::Duration::hours(1),
        extensions: Extensions::new(),
    };
    issuer.issue(grant).unwrap().token
}

/// Call the protected page with a token and return the status.
/// The whole path is tested, from the header to the page: checking the token alone would miss a
/// page that forgets to ask for it.
async fn status_with_token(client: &Client, token: &str) -> Status {
    let header = Header::new("Authorization", format!("Bearer {token}"));
    client
        .get(PROTECTED)
        .header(header)
        .dispatch()
        .await
        .status()
}

/// Send the login form of the default account.
async fn sign_in(client: &Client, password: &str) -> Status {
    let form = serde_urlencoded::to_string([
        ("username", "admin"),
        ("password", password),
        ("response_type", "code"),
        ("client_id", "LaserSmartClient"),
        ("redirect_uri", CALLBACK),
    ])
    .unwrap();
    let request = client.post("/login").header(ContentType::Form).body(form);
    request.dispatch().await.status()
}

/// The example configuration is what most users copy first. Its secret is on the Internet, so a
/// token signed with it proves nothing, even when the server was started with that very file.
#[tokio::test]
async fn a_token_signed_with_the_public_secret_is_refused() {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("config.example.yaml");
    let config = Config::from_file(example).unwrap();
    let real_secret = config.visualization.hmac_secret.clone();
    let client = server(config, "0.0.0.0").await;

    let forged = forged_token("administrator", PUBLIC_SECRET);
    assert_eq!(
        status_with_token(&client, &forged).await,
        Status::Unauthorized
    );
    // The same token with the real secret enters: the refusal is due to the signature alone.
    let genuine = forged_token("administrator", &real_secret);
    assert_eq!(status_with_token(&client, &genuine).await, Status::Ok);
}

/// The default account stays usable to try the program on a laptop, where only its owner can
/// connect. As soon as the network can reach the server, the public password is refused.
#[tokio::test]
async fn the_public_password_only_works_on_this_computer() {
    // 302 towards the consent page is the success of a sign-in, there is no 200 here.
    let local = server(Config::default(), "127.0.0.1").await;
    assert_eq!(sign_in(&local, "admin123").await, Status::Found);

    let open = server(Config::default(), "0.0.0.0").await;
    assert_eq!(sign_in(&open, "admin123").await, Status::Unauthorized);
}

/// Go through the sign-in and the consent, and return the authorization code.
async fn authorization_code(client: &Client, challenge: &str) -> String {
    assert_eq!(sign_in(client, "admin123").await, Status::Found);
    let page = client
        .get(format!(
            "/authorize?response_type=code&client_id=LaserSmartClient&redirect_uri={CALLBACK}\
             &code_challenge={challenge}&code_challenge_method=S256"
        ))
        .dispatch()
        .await;
    // The address of the form is in the page: building it here would hide a form that loses a
    // parameter, which is how the challenge disappeared before.
    let html = page.into_string().await.unwrap();
    // The form is used as the browser would: it must carry the challenge by itself.
    let action = regex::Regex::new(r#"action="([^"]*allow=true)""#).unwrap();
    let action = action.captures(&html).expect("a consent form")[1].to_string();
    let answer = client.post(action).dispatch().await;
    let location = answer.headers().get_one("Location").expect("a redirection");
    let url = url::Url::parse(location).unwrap();
    let code = url.query_pairs().find(|(name, _)| name == "code");
    code.expect("an authorization code").1.into_owned()
}

/// Exchange a code, with or without a verifier, and return the status.
async fn exchange(client: &Client, code: &str, verifier: Option<&str>) -> Status {
    // Exactly what a browser sends; the client has no password of its own, being public code.
    let mut form = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", CALLBACK),
        ("client_id", "LaserSmartClient"),
    ];
    form.extend(verifier.map(|value| ("code_verifier", value)));
    let body = serde_urlencoded::to_string(form).unwrap();
    let request = client.post("/token").header(ContentType::Form).body(body);
    request.dispatch().await.status()
}

/// The code travels in the address bar, the history and the logs of proxies. PKCE binds it to a
/// secret that never leaves the client, provided that the server really checks it.
#[tokio::test]
async fn a_stolen_code_is_worth_nothing_without_the_verifier() {
    // Same computation as a browser: BASE64URL(SHA256(verifier)), method "S256" of RFC 7636.
    use base64::Engine;
    let challenge =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER));
    let client = server(Config::default(), "127.0.0.1").await;

    // `None` is the important case: the thief simply omits the verifier, and the server must notice
    // that one is missing. A failed attempt burns the code, hence a new one each time.
    for stolen in [None, Some("another-verifier-guessed-by-the-attacker-01234")] {
        let code = authorization_code(&client, &challenge).await;
        assert_ne!(
            exchange(&client, &code, stolen).await,
            Status::Ok,
            "verifier: {stolen:?}"
        );
    }
    let code = authorization_code(&client, &challenge).await;
    // The real client still enters: a server that refuses everybody would pass the checks above.
    assert_eq!(exchange(&client, &code, Some(VERIFIER)).await, Status::Ok);
}

/// `enable_local_visualization` opens the console without a password on the screen of the
/// instrument. The server listens on the network at the same time, so "local" must be decided
/// from the connection itself and never from what the client writes.
#[tokio::test]
async fn the_local_access_cannot_be_borrowed() {
    // Without this setting nobody enters without a token, and the test would prove nothing.
    let mut config = Config::default();
    config.visualization.enable_local_visualization = true;
    let client = server(config, "0.0.0.0").await;

    // (address of the connection, additional header, expected status)
    let cases = [
        ("127.0.0.1:5000", None, Status::Ok),
        ("[::1]:5000", None, Status::Ok),
        // An IPv4 client of a server listening on `::` is seen this way.
        ("[::ffff:127.0.0.1]:5000", None, Status::Ok),
        (
            "127.0.0.1:5000",
            Some(("Origin", "https://localhost:8080")),
            Status::Ok,
        ),
        ("192.0.2.7:5000", None, Status::Unauthorized),
        // A remote client that writes the header itself.
        (
            "192.0.2.7:5000",
            Some(("X-Real-IP", "127.0.0.1")),
            Status::Unauthorized,
        ),
        // A proxy of this computer, working for a remote client.
        (
            "127.0.0.1:5000",
            Some(("X-Forwarded-For", "192.0.2.7")),
            Status::Unauthorized,
        ),
        // A foreign page opened in the browser of this computer.
        (
            "127.0.0.1:5000",
            Some(("Origin", "https://attacker.example")),
            Status::Unauthorized,
        ),
        // The same, after pointing its own name to 127.0.0.1.
        (
            "127.0.0.1:5000",
            Some(("Host", "attacker.example")),
            Status::Unauthorized,
        ),
    ];
    for (remote, header, expected) in cases {
        let mut request = client
            .get(PROTECTED)
            .remote(remote.parse::<std::net::SocketAddr>().unwrap());
        if let Some((name, value)) = header {
            request.add_header(Header::new(name, value));
            if name == "Host" {
                // The test client does not read this header by itself, unlike the real server.
                let host = rocket::http::uri::Host::parse(value).unwrap();
                request.inner_mut().set_host(host);
            }
        }
        // 401 and not 403: the server does not know who is calling.
        let status = request.dispatch().await.status();
        assert_eq!(status, expected, "from {remote} with {header:?}");
    }
}

/// The access without a token must not hide the user who signs in from the same computer: the web
/// console compares the name of `/userinfo` with the one of its token, and refuses a difference.
#[tokio::test]
async fn a_token_wins_over_the_local_access() {
    let mut config = Config::default();
    config.visualization.enable_local_visualization = true;
    // A secret of its own: the server replaces the published one.
    config.visualization.hmac_secret = "a-secret-known-by-this-test-only-0123456789".to_string();
    let genuine = forged_token("admin", &config.visualization.hmac_secret);
    // Same user and same rights, so the signature is the only difference.
    let forged = forged_token("admin", "another-secret-0123456789-0123456789");
    let client = server(config, "127.0.0.1").await;

    // (token, expected answer: the name given by the server, or the refusal)
    for (token, expected) in [
        (None, Ok("local")),
        (Some(&genuine), Ok("admin")),
        // Falling back on the local access would hide an expired session from the console.
        (Some(&forged), Err(Status::Unauthorized)),
    ] {
        // Same computer in the three cases: only the token may change the answer.
        let local: std::net::SocketAddr = "127.0.0.1:5000".parse().unwrap();
        let mut request = client.get("/userinfo").remote(local);
        if let Some(token) = token {
            request.add_header(Header::new("Authorization", format!("Bearer {token}")));
        }
        let response = request.dispatch().await;
        match expected {
            Ok(name) => {
                // `sub` is the field that the web console compares with its token.
                let user: serde_json::Value = response.into_json().await.unwrap();
                assert_eq!(user["sub"], name);
            }
            // 401 is what makes the console ask for a new sign-in.
            Err(status) => assert_eq!(response.status(), status),
        }
    }
}

/// `-v` writes the received form in the logs, which are then copied in bug reports.
#[test]
fn the_password_never_reaches_the_logs() {
    use rust_photoacoustic::visualization::auth::oauth2::AuthForm;
    let form = AuthForm {
        username: "alice".to_string(),
        password: "very-private".to_string(),
        response_type: "code".to_string(),
        client_id: "LaserSmartClient".to_string(),
        redirect_uri: CALLBACK.to_string(),
        state: None,
        scope: None,
        code_challenge: None,
        code_challenge_method: None,
    };
    // `alice` must stay: the name is what makes the log useful to its reader.
    let text = format!("{form:?}");
    assert!(text.contains("alice") && !text.contains("very-private"));
}

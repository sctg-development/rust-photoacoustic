// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! JWT issuer for thread-safe token management
//!
//! This module contains the JwtIssuer, a thread-safe wrapper around JwtTokenMap.

use chrono::{Duration, TimeZone, Utc};
use jsonwebtoken::{Algorithm, Validation};
use log;
use oxide_auth::primitives::grant::Grant;
use oxide_auth::primitives::issuer::{IssuedToken, Issuer, RefreshedToken};
use std::sync::{Arc, Mutex};

use super::claims::JwtClaims;
use super::token_map::JwtTokenMap;

/// A wrapper around `Arc<Mutex<JwtTokenMap>>` that implements the Issuer trait
pub struct JwtIssuer(pub Arc<Mutex<JwtTokenMap>>);

/// A clone shares the same tokens: the web server clones the issuer for each request, and a token
/// issued by one of them must be known by all the others.
impl Clone for JwtIssuer {
    fn clone(&self) -> Self {
        JwtIssuer(Arc::clone(&self.0))
    }
}

impl JwtIssuer {
    /// Create a new JwtIssuer with the given secret
    pub fn new(secret: &[u8]) -> Self {
        JwtIssuer(Arc::new(Mutex::new(JwtTokenMap::new(secret))))
    }

    /// Create a new JwtIssuer with RS256 algorithm using PEM encoded keys
    pub fn with_rs256_pem(
        private_key_pem: &[u8],
        public_key_pem: &[u8],
    ) -> Result<Self, jsonwebtoken::errors::Error> {
        let token_map = JwtTokenMap::with_rs256_pem(private_key_pem, public_key_pem)?;
        Ok(JwtIssuer(Arc::new(Mutex::new(token_map))))
    }

    /// Sets the JWT signing algorithm
    pub fn with_algorithm(&mut self, algorithm: Algorithm) -> &mut Self {
        {
            let mut map_guard = self.0.lock().unwrap();
            map_guard.algorithm = algorithm;
        }
        self
    }

    /// Sets the issuer name used in JWT claims
    pub fn with_issuer(&mut self, issuer: impl Into<String>) -> &mut Self {
        {
            let mut map = self.0.lock().unwrap();
            map.issuer = issuer.into();
        }
        self
    }

    /// Set the validity duration of all issued tokens
    pub fn valid_for(&mut self, duration: Duration) -> &mut Self {
        {
            let mut map = self.0.lock().unwrap();
            map.token_duration = Some(duration);
        }
        self
    }

    /// Add user information to token claims
    pub fn add_user_claims(&mut self, username: &str, permissions: &[String]) -> &mut Self {
        {
            let mut map = self.0.lock().unwrap();
            map.add_user_claims(username, permissions);
        }
        self
    }

    /// Print the decoded contents of a JWT token for debugging purposes
    ///
    /// The claims go to the debug log, never the token itself: whoever reads a valid token in a log can
    /// use it until it expires.
    ///
    /// # Errors
    ///
    /// A text for a person when the token is malformed, expired or signed with another key
    pub fn debug_token(&self, token: &str) -> Result<JwtClaims, String> {
        let map = self.map();

        let token_parts: Vec<&str> = token.split('.').collect();
        if token_parts.len() != 3 {
            return Err("Invalid JWT token format".to_string());
        }

        // Try to decode from map first
        if let Some(entry) = map.access_tokens.get(token) {
            log::debug!("Found token in map for client: {}", entry.grant.client_id);
        }

        // Try to decode as JWT
        let validation = Validation::new(map.algorithm);
        match jsonwebtoken::decode::<JwtClaims>(token, &map.verification_key, &validation) {
            Ok(token_data) => {
                log::debug!("JWT Claims: {:?}", token_data.claims);

                // Format expiry time
                let exp_time = Utc
                    .timestamp_opt(token_data.claims.exp, 0)
                    .single()
                    .ok_or("Invalid expiry time")?;
                log::debug!("Token expires at: {}", exp_time);

                // Check if token is expired
                let now = Utc::now();
                if exp_time < now {
                    log::debug!("Token is EXPIRED");
                } else {
                    let remaining = exp_time.signed_duration_since(now);
                    log::debug!("Token is valid for: {} seconds", remaining.num_seconds());
                }

                Ok(token_data.claims)
            }
            Err(e) => Err(format!("Failed to decode JWT: {}", e)),
        }
    }

    /// Internal helper to get mutex guard
    fn map_mut(&mut self) -> std::sync::MutexGuard<'_, JwtTokenMap> {
        self.0.lock().unwrap()
    }

    /// Internal helper to get mutex guard for reading
    fn map(&self) -> std::sync::MutexGuard<'_, JwtTokenMap> {
        self.0.lock().unwrap()
    }

    /// Return the `owner_id` (username) stored in a refresh token entry.
    ///
    /// Used by token-refresh handlers to look up the user's **current** permissions
    /// from the live [`AccessConfig`] before re-issuing a new access token, so that
    /// permission changes in `config.yaml` take effect immediately on the next refresh.
    ///
    /// Returns `None` if the refresh token is not found (e.g. server was restarted
    /// and the in-memory map was cleared).
    pub fn get_refresh_token_owner(&self, refresh_token: &str) -> Option<String> {
        let map = self.map();
        map.refresh_tokens
            .get(refresh_token)
            .map(|entry| entry.grant.owner_id.clone())
    }
}

/// Interface required by the OAuth library. Each call locks the tokens for its own duration only, so
/// that a slow client never blocks the others.
impl Issuer for JwtIssuer {
    fn issue(&mut self, grant: Grant) -> Result<IssuedToken, ()> {
        self.map_mut().issue(grant)
    }

    fn refresh(&mut self, refresh: &str, grant: Grant) -> Result<RefreshedToken, ()> {
        self.map_mut().refresh(refresh, grant)
    }

    fn recover_token<'a>(&'a self, token: &'a str) -> Result<Option<Grant>, ()> {
        self.map().recover_token(token)
    }

    fn recover_refresh<'a>(&'a self, token: &'a str) -> Result<Option<Grant>, ()> {
        self.map().recover_refresh(token)
    }
}

/// Same interface through a shared reference, which is all that a web request holds. A poisoned lock
/// gives an error here instead of a panic: one failed request must not stop the server.
impl Issuer for &JwtIssuer {
    fn issue(&mut self, grant: Grant) -> Result<IssuedToken, ()> {
        let mut guard = self.0.lock().map_err(|_| ())?;
        guard.issue(grant)
    }

    fn refresh(&mut self, refresh: &str, grant: Grant) -> Result<RefreshedToken, ()> {
        let mut guard = self.0.lock().map_err(|_| ())?;
        guard.refresh(refresh, grant)
    }

    fn recover_token<'b>(&'b self, token: &'b str) -> Result<Option<Grant>, ()> {
        let guard = self.0.lock().map_err(|_| ())?;
        guard.recover_token(token)
    }

    fn recover_refresh<'b>(&'b self, token: &'b str) -> Result<Option<Grant>, ()> {
        let guard = self.0.lock().map_err(|_| ())?;
        guard.recover_refresh(token)
    }
}

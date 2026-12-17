// Copyright (c) 2025 Ronan LE MEILLAT, SCTG Development
// This file is part of the rust-photoacoustic project and is licensed under the
// SCTG Development Non-Commercial License v1.0 (see LICENSE.md for details).

//! JWT key handling: every supported key family (HMAC, RSA, EC), refusal of algorithms that do
//! not match the key type, sign/verify round trips, and the public JWK published for clients.
//!
//! These keys protect the API, so the negative cases matter as much as the positive ones: a
//! wrong secret, a tampered token or an algorithm/key mismatch must never validate.

use jsonwebtoken::{decode, encode, Algorithm, Header, Validation};
use rsa::pkcs1::{EncodeRsaPrivateKey, EncodeRsaPublicKey, LineEnding};
use rsa::{RsaPrivateKey, RsaPublicKey};
use rust_photoacoustic::visualization::auth::jwt::{JwkKeySet, JwtKeyConfig};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct Claims {
    sub: String,
    exp: usize,
}

fn claims() -> Claims {
    Claims {
        sub: "alice".into(),
        exp: 4_102_444_800,
    } // year 2100
}

fn sign(key: &JwtKeyConfig) -> String {
    encode(&Header::new(key.algorithm), &claims(), &key.encoding_key).unwrap()
}

fn verify(key: &JwtKeyConfig, token: &str) -> bool {
    decode::<Claims>(token, &key.decoding_key, &Validation::new(key.algorithm)).is_ok()
}

// Throw-away P-256 key pair generated only for these tests. It protects nothing.
const EC_PRIVATE: &str = "-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgHKwlRq6+pMnw8SHx
E32IKm8XYj/efe5sGAVfl9COh/ehRANCAAQnJ/nwlyWfHyRJqBmHnFAbBgn+eGld
nZWF6UaP/CaMsu1GDfpNqwjoYx3Luv+tDwA9cgYHjLcNDMYePTV8h13E
-----END PRIVATE KEY-----
";
const EC_PUBLIC: &str = "-----BEGIN PUBLIC KEY-----
MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEJyf58Jclnx8kSagZh5xQGwYJ/nhp
XZ2VhelGj/wmjLLtRg36TasI6GMdy7r/rQ8APXIGB4y3DQzGHj01fIddxA==
-----END PUBLIC KEY-----
";

/// Two RSA key pairs, generated once: 2048-bit key generation is slow in a debug build.
fn rsa_pairs() -> &'static [(String, String); 2] {
    static PAIRS: std::sync::OnceLock<[(String, String); 2]> = std::sync::OnceLock::new();
    PAIRS.get_or_init(|| {
        let make = || {
            let private = RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 2048).unwrap();
            let public = RsaPublicKey::from(&private);
            (
                private.to_pkcs1_pem(LineEnding::LF).unwrap().to_string(),
                public.to_pkcs1_pem(LineEnding::LF).unwrap(),
            )
        };
        [make(), make()]
    })
}

fn rsa_pair() -> (String, String) {
    rsa_pairs()[0].clone()
}

fn other_rsa_pair() -> (String, String) {
    rsa_pairs()[1].clone()
}

#[test]
fn symmetric_keys_sign_and_verify_and_reject_forgeries() {
    for alg in [Algorithm::HS256, Algorithm::HS384, Algorithm::HS512] {
        let key = JwtKeyConfig::new_symmetric(b"a-long-enough-shared-secret", alg).unwrap();
        let token = sign(&key);
        assert!(verify(&key, &token), "{alg:?} round trip");

        let other = JwtKeyConfig::new_symmetric(b"another-secret", alg).unwrap();
        assert!(
            !verify(&other, &token),
            "{alg:?}: wrong secret must not validate"
        );

        let mut forged = token.clone();
        forged.push('x');
        assert!(
            !verify(&key, &forged),
            "{alg:?}: tampered token must not validate"
        );
    }
    assert!(verify(
        &JwtKeyConfig::default_from_secret(b"s"),
        &sign(&JwtKeyConfig::default_from_secret(b"s"))
    ));
    for wrong in [Algorithm::RS256, Algorithm::ES256, Algorithm::PS256] {
        assert!(
            JwtKeyConfig::new_symmetric(b"s", wrong).is_err(),
            "{wrong:?} is not symmetric"
        );
    }
}

#[test]
fn debug_output_never_contains_key_material() {
    let key = JwtKeyConfig::new_symmetric(b"super-secret-value", Algorithm::HS256).unwrap();
    let shown = format!("{key:?}");
    assert!(!shown.contains("super-secret-value"), "{shown}");
}

#[test]
fn an_algorithm_confusion_attack_is_not_accepted() {
    // A token signed with HS256 using the *public* key as secret must not pass as RS256.
    let (private, public) = rsa_pair();
    let rsa =
        JwtKeyConfig::new_rsa_from_pem(private.as_bytes(), public.as_bytes(), Algorithm::RS256)
            .unwrap();
    let forged = encode(
        &Header::new(Algorithm::HS256),
        &claims(),
        &jsonwebtoken::EncodingKey::from_secret(public.as_bytes()),
    )
    .unwrap();
    assert!(!verify(&rsa, &forged));
}

#[test]
fn rsa_keys_from_pem_and_from_files() {
    let (private, public) = rsa_pair();
    for alg in [
        Algorithm::RS256,
        Algorithm::RS384,
        Algorithm::RS512,
        Algorithm::PS256,
    ] {
        let key =
            JwtKeyConfig::new_rsa_from_pem(private.as_bytes(), public.as_bytes(), alg).unwrap();
        assert!(verify(&key, &sign(&key)), "{alg:?} round trip");
    }
    let key =
        JwtKeyConfig::new_rsa_from_pem(private.as_bytes(), public.as_bytes(), Algorithm::RS256)
            .unwrap();
    let (other_private, other_public) = other_rsa_pair();
    let other = JwtKeyConfig::new_rsa_from_pem(
        other_private.as_bytes(),
        other_public.as_bytes(),
        Algorithm::RS256,
    )
    .unwrap();
    assert!(
        !verify(&other, &sign(&key)),
        "a token signed by another key must not validate"
    );

    assert!(JwtKeyConfig::new_rsa_from_pem(
        private.as_bytes(),
        public.as_bytes(),
        Algorithm::HS256
    )
    .is_err());
    assert!(
        JwtKeyConfig::new_rsa_from_pem(b"garbage", public.as_bytes(), Algorithm::RS256).is_err()
    );
    assert!(
        JwtKeyConfig::new_rsa_from_pem(private.as_bytes(), b"garbage", Algorithm::RS256).is_err()
    );

    let dir = tempfile::tempdir().unwrap();
    let (priv_path, pub_path) = (
        dir.path().join("private.pem"),
        dir.path().join("public.pem"),
    );
    std::fs::write(&priv_path, &private).unwrap();
    std::fs::write(&pub_path, &public).unwrap();
    let from_files = JwtKeyConfig::new_rsa(&priv_path, &pub_path, Algorithm::RS256).unwrap();
    assert!(verify(&from_files, &sign(&key)));
    assert!(JwtKeyConfig::new_rsa(dir.path().join("none"), &pub_path, Algorithm::RS256).is_err());
    assert!(JwtKeyConfig::new_rsa(&priv_path, dir.path().join("none"), Algorithm::RS256).is_err());
    assert!(JwtKeyConfig::new_rsa(&priv_path, &pub_path, Algorithm::ES256).is_err());
}

#[test]
fn ec_keys_from_pem_and_from_files() {
    let key = JwtKeyConfig::new_ec_from_pem(
        EC_PRIVATE.as_bytes(),
        EC_PUBLIC.as_bytes(),
        Algorithm::ES256,
    )
    .unwrap();
    assert!(verify(&key, &sign(&key)));
    for wrong in [Algorithm::HS256, Algorithm::RS256, Algorithm::EdDSA] {
        assert!(
            JwtKeyConfig::new_ec_from_pem(EC_PRIVATE.as_bytes(), EC_PUBLIC.as_bytes(), wrong)
                .is_err(),
            "{wrong:?} is not an EC algorithm"
        );
    }
    assert!(
        JwtKeyConfig::new_ec_from_pem(b"garbage", EC_PUBLIC.as_bytes(), Algorithm::ES256).is_err()
    );

    let dir = tempfile::tempdir().unwrap();
    let (priv_path, pub_path) = (dir.path().join("ec.key"), dir.path().join("ec.pub"));
    std::fs::write(&priv_path, EC_PRIVATE).unwrap();
    std::fs::write(&pub_path, EC_PUBLIC).unwrap();
    let from_files = JwtKeyConfig::new_ec(&priv_path, &pub_path, Algorithm::ES256).unwrap();
    assert!(verify(&from_files, &sign(&key)));
    assert!(JwtKeyConfig::new_ec(dir.path().join("none"), &pub_path, Algorithm::ES256).is_err());
    assert!(JwtKeyConfig::new_ec(&priv_path, &pub_path, Algorithm::HS256).is_err());
}

#[test]
fn jwk_is_derived_from_the_public_key_with_a_stable_thumbprint() {
    let (_, public) = rsa_pair();
    let jwk = JwkKeySet::create_jwk_from_pem(public.as_bytes()).unwrap();
    let again = JwkKeySet::create_jwk_from_pem(public.as_bytes()).unwrap();
    assert_eq!(
        jwk.common.key_id, again.common.key_id,
        "thumbprint is deterministic"
    );
    assert!(jwk.common.key_id.as_ref().is_some_and(|k| !k.is_empty()));

    let (_, other_public) = other_rsa_pair();
    let other = JwkKeySet::create_jwk_from_pem(other_public.as_bytes()).unwrap();
    assert_ne!(
        jwk.common.key_id, other.common.key_id,
        "different keys, different kid"
    );

    let set = JwkKeySet { keys: vec![jwk] };
    let json = serde_json::to_value(&set).unwrap();
    assert_eq!(json["keys"][0]["kty"], "RSA");
    assert!(json["keys"][0]["n"].as_str().is_some_and(|n| !n.is_empty()));
    assert_eq!(json["keys"][0]["use"], "sig");

    assert!(JwkKeySet::create_jwk_from_pem(b"not a key").is_err());
    assert!(
        JwkKeySet::create_jwk_from_pem(&[0xff, 0xfe]).is_err(),
        "invalid UTF-8"
    );
}

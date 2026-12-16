//! Keys are generated here, per test, and never written down.

use super::*;
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{
    ECDSA_P256_SHA256_ASN1_SIGNING, ECDSA_P256_SHA256_FIXED_SIGNING,
    ECDSA_P384_SHA384_ASN1_SIGNING, EcdsaKeyPair, EcdsaSigningAlgorithm, KeyPair,
};
use base64::engine::general_purpose::STANDARD;

fn key_pair(alg: &'static EcdsaSigningAlgorithm) -> EcdsaKeyPair {
    EcdsaKeyPair::generate(alg).expect("generate a key")
}

fn spki(k: &EcdsaKeyPair) -> Vec<u8> {
    k.public_key().as_der().expect("spki").as_ref().to_vec()
}

fn sign(k: &EcdsaKeyPair, msg: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(k.sign(&SystemRandom::new(), msg).expect("sign").as_ref())
}

fn device() -> Uuid {
    Uuid::from_u128(0x4444_0000_0000_0000_0000_0000_0000_0001)
}

const NONCE: &str = "abcdefghijklmnopqrstuvwxyz0123456789-_ABCDE";

#[test]
fn the_signed_bytes_are_six_lines_in_a_fixed_order() {
    let bytes = signing_input(device(), 1_800_000_000, NONCE);
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(
        text,
        format!(
            "oxy-frontline-device-token:v1\nPOST\n/api/frontline/device/token\n\
             44440000-0000-0000-0000-000000000001\n1800000000\n{NONCE}"
        )
    );
}

#[test]
fn a_p256_spki_parses_in_any_base64_spelling_to_one_canonical_key() {
    let k = key_pair(&ECDSA_P256_SHA256_ASN1_SIGNING);
    let der = spki(&k);
    let url = DevicePublicKey::parse(&URL_SAFE_NO_PAD.encode(&der)).expect("url-safe");
    let std = DevicePublicKey::parse(&STANDARD.encode(&der)).expect("standard, padded");
    assert_eq!(url, std);
    assert_eq!(url.spki_b64, URL_SAFE_NO_PAD.encode(&der));
    assert_eq!(
        url.key_id,
        URL_SAFE_NO_PAD.encode(digest(&SHA256, &der).as_ref())
    );
    assert_eq!(url.key_id.len(), 43);
}

#[test]
fn anything_but_a_p256_spki_is_refused() {
    let p384 = key_pair(&ECDSA_P384_SHA384_ASN1_SIGNING);
    assert_eq!(
        DevicePublicKey::parse(&URL_SAFE_NO_PAD.encode(spki(&p384))),
        Err(KeyError::NotP256)
    );
    // A bare X9.62 point is a key, but not the SPKI the protocol names.
    let p256 = key_pair(&ECDSA_P256_SHA256_ASN1_SIGNING);
    assert_eq!(
        DevicePublicKey::parse(&URL_SAFE_NO_PAD.encode(p256.public_key().as_ref())),
        Err(KeyError::NotP256)
    );
    assert_eq!(
        DevicePublicKey::parse(&URL_SAFE_NO_PAD.encode([0x30, 0x03, 0x02, 0x01, 0x00])),
        Err(KeyError::NotP256)
    );
    assert_eq!(
        DevicePublicKey::parse("not base64!"),
        Err(KeyError::NotBase64)
    );
    assert_eq!(DevicePublicKey::parse(""), Err(KeyError::NotBase64));
    assert_eq!(
        DevicePublicKey::parse(&"A".repeat(600)),
        Err(KeyError::NotBase64)
    );
}

#[test]
fn a_der_signature_and_a_raw_signature_both_verify() {
    let der_key = key_pair(&ECDSA_P256_SHA256_ASN1_SIGNING);
    let stored = DevicePublicKey::parse(&URL_SAFE_NO_PAD.encode(spki(&der_key))).unwrap();
    let msg = signing_input(device(), 1_800_000_000, NONCE);
    assert!(verify(&stored.spki_b64, &msg, &sign(&der_key, &msg)));

    // WebCrypto's r‖s form, from a key of the same curve.
    let raw_key = key_pair(&ECDSA_P256_SHA256_FIXED_SIGNING);
    let stored_raw = DevicePublicKey::parse(&URL_SAFE_NO_PAD.encode(spki(&raw_key))).unwrap();
    let raw_sig = sign(&raw_key, &msg);
    assert_eq!(URL_SAFE_NO_PAD.decode(&raw_sig).unwrap().len(), 64);
    assert!(verify(&stored_raw.spki_b64, &msg, &raw_sig));
}

#[test]
fn another_key_another_message_or_garbage_does_not_verify() {
    let k = key_pair(&ECDSA_P256_SHA256_ASN1_SIGNING);
    let other = key_pair(&ECDSA_P256_SHA256_ASN1_SIGNING);
    let stored = DevicePublicKey::parse(&URL_SAFE_NO_PAD.encode(spki(&k))).unwrap();
    let msg = signing_input(device(), 1_800_000_000, NONCE);
    assert!(!verify(&stored.spki_b64, &msg, &sign(&other, &msg)));
    let later = signing_input(device(), 1_800_000_001, NONCE);
    assert!(!verify(&stored.spki_b64, &later, &sign(&k, &msg)));
    let another_device = signing_input(Uuid::from_u128(7), 1_800_000_000, NONCE);
    assert!(!verify(&stored.spki_b64, &another_device, &sign(&k, &msg)));
    assert!(!verify(&stored.spki_b64, &msg, ""));
    assert!(!verify(&stored.spki_b64, &msg, "not base64!"));
    assert!(!verify(&stored.spki_b64, &msg, &"A".repeat(300)));
    assert!(!verify("garbage", &msg, &sign(&k, &msg)));
}

#[test]
fn a_timestamp_is_fresh_within_five_minutes_either_way() {
    let now = 1_800_000_000;
    assert!(fresh(now, now));
    assert!(fresh(now - SKEW_SECONDS, now));
    assert!(fresh(now + SKEW_SECONDS, now));
    assert!(!fresh(now - SKEW_SECONDS - 1, now));
    assert!(!fresh(now + SKEW_SECONDS + 1, now));
    assert!(!fresh(i64::MIN, now));
    assert!(!fresh(i64::MAX, now));
}

#[test]
fn a_nonce_is_16_to_128_base64url_characters() {
    assert!(valid_nonce(NONCE));
    assert!(valid_nonce(&"a".repeat(16)));
    assert!(valid_nonce(&"a".repeat(128)));
    assert!(!valid_nonce(&"a".repeat(15)));
    assert!(!valid_nonce(&"a".repeat(129)));
    assert!(!valid_nonce("abcdefghijklmnop\n"));
    assert!(!valid_nonce("abcdefghijklmno+/"));
}

#[test]
fn debug_names_the_key_id_only() {
    let k = key_pair(&ECDSA_P256_SHA256_ASN1_SIGNING);
    let stored = DevicePublicKey::parse(&URL_SAFE_NO_PAD.encode(spki(&k))).unwrap();
    let shown = format!("{stored:?}");
    assert!(shown.contains(&stored.key_id));
    assert!(!shown.contains(&stored.spki_b64));
}

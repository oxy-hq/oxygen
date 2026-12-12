use super::*;

#[test]
fn claim_code_is_deterministic_per_device() {
    let id = Uuid::new_v4();
    let a = derive_claim_code(id, b"salt");
    let b = derive_claim_code(id, b"salt");
    assert_eq!(a, b);
}

#[test]
fn claim_code_differs_per_device() {
    let salt = b"salt";
    let a = derive_claim_code(Uuid::new_v4(), salt);
    let b = derive_claim_code(Uuid::new_v4(), salt);
    assert_ne!(a, b);
}

#[test]
fn claim_code_changes_with_salt() {
    let id = Uuid::new_v4();
    assert_ne!(derive_claim_code(id, b"a"), derive_claim_code(id, b"b"));
}

#[test]
fn claim_code_avoids_ambiguous_chars() {
    let code = derive_claim_code(Uuid::new_v4(), b"salt");
    for c in code.chars() {
        assert!(
            !"01OIl".contains(c),
            "claim code `{code}` contains ambiguous char `{c}`"
        );
    }
}

#[test]
fn announce_signature_roundtrip() {
    let secret = generate_device_secret();
    let id = Uuid::new_v4();
    let ts = 1000;
    let sig = expected_announce_signature(&secret, id, ts);
    // Idempotent: same inputs → same output.
    assert_eq!(sig, expected_announce_signature(&secret, id, ts));
    // Different timestamp → different signature.
    assert_ne!(sig, expected_announce_signature(&secret, id, ts + 1));
}

/// Cross-language compatibility vector. The device-side Python
/// implementation in `video-poc/edge/worker/identity.py` MUST
/// produce the same hex for the same inputs. If this test
/// drifts, every fleet-deployed device's announce/bootstrap
/// stops working until a coordinated rollback — must be a
/// deliberate change on both sides.
///
/// The pinned value was computed once via
/// `python3 -c "from worker.identity import _announce_signature; ..."`
/// and asserted to match this Rust output.
#[test]
fn announce_signature_compat_vector() {
    let secret: Vec<u8> = (0u8..32).collect();
    let id = Uuid::parse_str("00000000-0000-7000-8000-000000000000").unwrap();
    let ts = 1_700_000_000_i64;
    let sig = expected_announce_signature(&secret, id, ts);
    assert_eq!(
        hex::encode(sig),
        "ef4d4b583f463600a4d61945fef776fb0d4eefe6a2335e97052b2ccdb24d1028",
        "wire format drifted — coordinate with video-poc/edge/worker/identity.py"
    );
}

#[test]
fn constant_time_eq_matches_only_equal_slices() {
    assert!(constant_time_eq(b"abc", b"abc"));
    assert!(!constant_time_eq(b"abc", b"abd"));
    assert!(!constant_time_eq(b"abc", b"ab"));
}

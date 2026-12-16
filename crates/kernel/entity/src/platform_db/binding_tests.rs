use super::*;
use crate::platform_db::ConnectFuture;

/// Models what the AES-GCM envelope promises about associated data without
/// the cipher (the kernel has none): a blob carries the data it was sealed
/// with and opens only when given the same again. Unbound is bound to the
/// empty data. The real envelope's tests (`oxy_platform`) hold the cipher to it.
struct Aead;

impl PlatformDb for Aead {
    type Error = String;

    fn connect(&self) -> ConnectFuture<'_, String> {
        Box::pin(async { Err("no database".to_string()) })
    }

    fn master_key_text_for_signing(&self) -> Option<String> {
        None
    }

    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        self.seal_bound(plaintext, b"")
    }

    fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
        self.open_bound(sealed, b"")
    }

    fn seal_bound(&self, plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>, String> {
        let mut out = vec![u8::try_from(aad.len()).unwrap()];
        out.extend_from_slice(aad);
        out.extend_from_slice(plaintext);
        Ok(out)
    }

    fn open_bound(&self, sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>, String> {
        let (len, rest) = sealed.split_first().ok_or("empty")?;
        let (sealed_with, plaintext) = rest.split_at(usize::from(*len));
        if sealed_with == aad {
            Ok(plaintext.to_vec())
        } else {
            Err(format!("tag mismatch ({} bytes of data)", aad.len()))
        }
    }
}

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

/// Every column, for one row and one name, so a test can say "every other
/// binding".
fn every_column(row: Uuid, name: &str) -> Vec<Binding> {
    vec![
        Binding::airhouse_bearer(row),
        Binding::oltp_tenant_owner(row),
        Binding::oltp_tenant_analyst(row),
        Binding::oltp_role(row, name),
        Binding::oltp_branch_owner(row),
        Binding::oltp_branch_role(row, name),
        Binding::oltp_env_branch_owner(row),
        Binding::oltp_env_branch_role(row, name),
        Binding::camera_device_secret(row),
    ]
}

#[test]
fn a_bound_value_opens_only_as_its_own_column_and_row() {
    let at = Binding::oltp_role(id(1), "oxy_app_shop_rw");
    let sealed = seal_as(true, &Aead, &at, b"pw").unwrap();
    assert_eq!(open(&Aead, &at, &sealed).unwrap(), b"pw");
    // Not as unbound: the binding cannot be stripped.
    assert!(Aead.open(&sealed).is_err());
    // Not as another tenant's row, another role, or another column.
    assert!(
        open(
            &Aead,
            &Binding::oltp_role(id(2), "oxy_app_shop_rw"),
            &sealed
        )
        .is_err()
    );
    assert!(
        open(
            &Aead,
            &Binding::oltp_role(id(1), "oxy_app_other_rw"),
            &sealed
        )
        .is_err()
    );
    for other in every_column(id(1), "oxy_app_shop_rw") {
        if other != at {
            assert!(open(&Aead, &other, &sealed).is_err(), "{other:?}");
        }
    }
}

#[test]
fn an_unbound_value_still_opens_for_any_row() {
    let sealed = Aead.seal(b"bearer").unwrap();
    for at in every_column(id(7), "r") {
        assert_eq!(open(&Aead, &at, &sealed).unwrap(), b"bearer", "{at:?}");
    }
    // And sealing unbound through the helper is the plain envelope, the
    // bytes every existing row holds.
    let at = Binding::airhouse_bearer(id(7));
    assert_eq!(seal_as(false, &Aead, &at, b"bearer").unwrap(), sealed);
}

/// A value neither framing opens reports the unbound attempt's error, the one
/// callers saw before bound values existed.
#[test]
fn a_value_that_opens_neither_way_reports_the_unbound_error() {
    let sealed = seal_as(true, &Aead, &Binding::airhouse_bearer(id(1)), b"x").unwrap();
    let err = open(&Aead, &Binding::airhouse_bearer(id(2)), &sealed).unwrap_err();
    assert_eq!(err, "tag mismatch (0 bytes of data)");
}

/// No two columns, rows or names share associated data, and the name cannot
/// be shifted into the id.
#[test]
fn every_binding_has_its_own_associated_data() {
    let mut all = every_column(id(1), "a");
    all.extend(every_column(id(2), "a"));
    all.extend(every_column(id(1), "b"));
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            if a != b {
                assert_ne!(a.associated_data(), b.associated_data());
            }
        }
    }
    let data = Binding::oltp_branch_role(id(3), "r")
        .associated_data()
        .to_vec();
    assert!(data.starts_with(b"oxy/bound/v2/oltp_branch_roles.password_ciphertext\0"));
    assert!(data.ends_with(b"r"));
}

/// The rollout's second step: new values are written bound, so each opens as
/// its own row and column and not as an unbound value.
#[test]
fn new_values_are_written_bound() {
    for at in every_column(id(1), "r") {
        let sealed = seal(&Aead, &at, b"s").unwrap();
        assert_eq!(open(&Aead, &at, &sealed).unwrap(), b"s");
        assert!(Aead.open(&sealed).is_err(), "{at:?} was written unbound");
    }
}

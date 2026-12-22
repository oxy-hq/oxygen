use super::*;

#[test]
fn a_release_with_no_body_allows_nothing() {
    for body in [&b""[..], b"  \n", b"{}", br#"{"allow":null}"#] {
        assert_eq!(release_allow(body).unwrap(), None, "{body:?}");
    }
}

#[test]
fn a_release_body_says_the_sender_or_the_domain() {
    assert_eq!(
        release_allow(br#"{"allow":"sender"}"#).unwrap(),
        Some(Allow::Sender)
    );
    assert_eq!(
        release_allow(br#"{"allow":"domain"}"#).unwrap(),
        Some(Allow::Domain)
    );
}

#[test]
fn a_body_that_says_anything_else_releases_nothing() {
    for body in [
        &br#"{"allow":"everyone"}"#[..],
        br#"{"alow":"sender"}"#,
        b"sender",
    ] {
        let refused = release_allow(body).expect_err("refused");
        assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(refused.code, "invalid_release");
    }
}

#[test]
fn a_release_allows_the_address_or_its_domain() {
    let from = Some(" AP@Vendor.com");
    assert_eq!(pattern_for(from, Allow::Sender).unwrap(), "ap@vendor.com");
    assert_eq!(pattern_for(from, Allow::Domain).unwrap(), "*@vendor.com");
}

#[test]
fn a_release_cannot_allow_what_a_person_could_not_type() {
    let public = pattern_for(Some("pat@gmail.com"), Allow::Domain).expect_err("refused");
    assert_eq!(public.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(public.code, "public_domain");
    assert_eq!(
        pattern_for(Some("pat@gmail.com"), Allow::Sender).unwrap(),
        "pat@gmail.com"
    );
    for (from, allow) in [
        (None, Allow::Sender),
        (None, Allow::Domain),
        (Some("not-an-address"), Allow::Domain),
    ] {
        let refused = pattern_for(from, allow).expect_err("refused");
        assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}

use proptest::prelude::*;

use super::super::{normalize_in, validate_in};
use super::*;

const CALLEE: Uuid = Uuid::from_u128(7);
const ID: Uuid = Uuid::from_u128(9);

fn staging() -> Handoff {
    Handoff::new(CALLEE, &AppEnvironment::Staging, "inbox", ID)
}

fn production() -> Handoff {
    Handoff::new(CALLEE, &AppEnvironment::Production, "inbox", ID)
}

#[test]
fn a_key_names_the_sender_the_handoff_and_the_file() {
    assert_eq!(
        production().key(1, "customer-app-storage/x/mail/m_1/1-a_b.pdf"),
        format!("customer-app-storage/{CALLEE}/from/inbox/{ID}/1-1-a_b.pdf")
    );
    assert_eq!(
        staging().prefix(),
        format!("customer-app-storage/{CALLEE}~staging/from/inbox/{ID}/")
    );
}

#[test]
fn names_are_made_safe_and_two_of_one_name_stay_apart() {
    let name = |n, source: &str| {
        let key = production().key(n, source);
        key.strip_prefix(&production().prefix())
            .unwrap()
            .to_string()
    };
    assert_eq!(name(1, "a/ré çu.pdf"), "1-r___u.pdf");
    assert_eq!(name(2, "a/x\\..\\y.pdf"), "2-x_.._y.pdf");
    assert_eq!(name(3, "a/.."), "3-file");
    assert_eq!(name(4, ""), "4-file");
    assert_eq!(name(5, "one/a.pdf"), "5-a.pdf");
    assert_eq!(name(6, "two/a.pdf"), "6-a.pdf");
}

#[test]
fn a_long_name_is_cut_in_its_stem() {
    let key = production().key(1, &format!("mail/{}.pdf", "x".repeat(400)));
    let name = key.rsplit('/').next().unwrap();
    assert!(name.ends_with("x.pdf"), "{name}");
    assert_eq!(name.len(), "1-".len() + MAX_SAFE_NAME);
    let all_dots = production().key(1, &format!("a.{}", "y".repeat(400)));
    assert!(all_dots.rsplit('/').next().unwrap().len() <= 2 + MAX_SAFE_NAME);
}

/// What a delivery trusts: only this callee, this environment, this sender and
/// this event.
#[test]
fn a_handoff_holds_only_its_own_keys() {
    let ours = staging();
    assert!(ours.holds(&ours.key(1, "a.pdf")));
    let own = |rest: &str| format!("customer-app-storage/{CALLEE}~staging/{rest}");
    for refused in [
        own("uploads/secret.pdf"),
        own(&format!("from/other/{ID}/1-a.pdf")),
        own(&format!("from/inbox/{}/1-a.pdf", Uuid::from_u128(10))),
        own(&format!("from/inbox/{ID}/")),
        own(&format!("from/inbox/{ID}/..")),
        own(&format!("from/inbox/{ID}/../../../uploads/secret.pdf")),
        own(&format!("from/inbox/{ID}/deeper/1-a.pdf")),
        // Production's silo, which staging reads through to.
        production().key(1, "a.pdf"),
        // Another app's.
        Handoff::new(Uuid::from_u128(8), &AppEnvironment::Staging, "inbox", ID).key(1, "a.pdf"),
        "1-a.pdf".to_string(),
        String::new(),
    ] {
        assert!(!ours.holds(&refused), "{refused}");
    }
}

#[test]
fn a_file_is_shown_by_the_senders_own_name_for_it() {
    assert_eq!(shown_name("mail/m_1/1-a b.pdf"), "1-a b.pdf");
    assert_eq!(shown_name("mail/"), "file");
    assert_eq!(shown_name(&"é".repeat(500)).chars().count(), MAX_SHOWN_NAME);
    assert_eq!(
        shown_name("statement december.pdf"),
        "statement december.pdf"
    );
}

/// A name is the sender's to choose: no path, no control character, never a
/// step up or in place.
#[test]
fn a_chosen_name_is_made_safe_to_show() {
    assert_eq!(shown_name("../../etc/passwd"), "passwd");
    assert_eq!(shown_name("C:\\Users\\a b.pdf"), "a b.pdf");
    assert_eq!(shown_name(" a\0b\r\n.pdf\u{7f} "), "ab.pdf");
    for nothing in ["", "  ", ".", "..", "a/..", "a\\.", "\0"] {
        assert_eq!(shown_name(nothing), "file", "{nothing:?}");
    }
    assert_eq!(longest_shown_name().len(), 4 * MAX_SHOWN_NAME);
    assert_eq!(shown_name(&longest_shown_name()), longest_shown_name());
}

proptest! {
    /// Whatever the sender's key says, the copy lands directly under this
    /// handoff's prefix, at a key the storage plane reads back unchanged.
    #[test]
    fn any_source_key_lands_under_the_prefix(source in "\\PC{0,300}", n in 1usize..=MAX_HANDED_FILES) {
        for handoff in [production(), staging()] {
            let key = handoff.key(n, &source);
            prop_assert!(handoff.holds(&key), "{key}");
            prop_assert_eq!(&validate_in(handoff.silo(), &key).unwrap(), &key);
            prop_assert_eq!(&normalize_in(handoff.silo(), &key, false).unwrap(), &key);
        }
    }

    /// Raw bytes a caller may put in a string: separators, dots and controls.
    #[test]
    fn hostile_keys_never_leave_the_prefix(source in "[./\\\\\u{0}\u{1}%~a]{0,60}", n in 1usize..=MAX_HANDED_FILES) {
        let handoff = staging();
        prop_assert!(handoff.holds(&handoff.key(n, &source)));
    }

    /// Two files of one handoff never share a key, whatever they are called,
    /// and the same list gives the same keys again.
    #[test]
    fn files_of_a_handoff_never_collide(sources in proptest::collection::vec("[a-z0-9.\\-/]{0,12}", 1..=MAX_HANDED_FILES)) {
        let keys = |h: &Handoff| -> Vec<String> {
            sources.iter().enumerate().map(|(i, s)| h.key(i + 1, s)).collect()
        };
        let made = keys(&production());
        let distinct: std::collections::BTreeSet<&String> = made.iter().collect();
        prop_assert_eq!(distinct.len(), sources.len());
        prop_assert_eq!(&keys(&production()), &made);
    }

    /// The extension survives any cut.
    #[test]
    fn a_cut_name_keeps_its_extension(stem in "[a-z]{1,300}", ext in "[a-z0-9]{1,8}") {
        let key = production().key(1, &format!("{stem}.{ext}"));
        let suffix = format!(".{ext}");
        prop_assert!(key.ends_with(&suffix));
    }
}

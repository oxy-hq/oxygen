//! `find_linkable` against a fake [`SlackDirectory`]: which answers link a
//! person, which are remembered as a miss, and that a fault a retry can fix
//! stays an `Err` and is not remembered.

use std::sync::Mutex;

use async_trait::async_trait;
use oxy_shared::errors::OxyError;
use uuid::Uuid;

use super::{Lookup, find_linkable, recently_missed};
use crate::directory::{DirectoryMatch, DirectoryMember, SlackDirectory};

/// Answers every lookup with one canned result and records what it was asked.
struct FakeDirectory {
    answer: Result<DirectoryMatch, String>,
    asked: Mutex<Vec<(String, String)>>,
}

impl FakeDirectory {
    fn answering(answer: Result<DirectoryMatch, String>) -> Self {
        Self {
            answer,
            asked: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl SlackDirectory for FakeDirectory {
    async fn find_by_email(
        &self,
        bot_token: &str,
        email: &str,
    ) -> Result<DirectoryMatch, OxyError> {
        self.asked
            .lock()
            .unwrap()
            .push((bot_token.to_string(), email.to_string()));
        self.answer.clone().map_err(OxyError::RuntimeError)
    }
}

fn member(id: &str) -> DirectoryMember {
    DirectoryMember {
        id: id.into(),
        deleted: false,
        is_bot: false,
        is_stranger: false,
    }
}

/// A fresh installation and person, so the per-pod miss memory of one test
/// never answers for another.
fn lookup() -> Lookup<'static> {
    Lookup {
        installation_id: Uuid::new_v4(),
        bot_token: "xoxb-test",
        user: Uuid::new_v4(),
        email: "ana@example.com",
    }
}

#[tokio::test]
async fn a_live_member_is_linkable_and_not_remembered_as_a_miss() {
    let directory = FakeDirectory::answering(Ok(DirectoryMatch::Member(member("U1"))));
    let asked = lookup();
    let found = find_linkable(&directory, &asked).await.unwrap();
    assert_eq!(found.as_deref(), Some("U1"));
    assert!(!recently_missed(asked.installation_id, asked.user));
    assert_eq!(
        *directory.asked.lock().unwrap(),
        vec![("xoxb-test".to_string(), "ana@example.com".to_string())],
        "the org's token and the member's address reach the directory"
    );
}

#[tokio::test]
async fn deleted_bot_and_stranger_accounts_are_never_linked() {
    for account in [
        DirectoryMember {
            deleted: true,
            ..member("U1")
        },
        DirectoryMember {
            is_bot: true,
            ..member("U1")
        },
        DirectoryMember {
            is_stranger: true,
            ..member("U1")
        },
    ] {
        let directory = FakeDirectory::answering(Ok(DirectoryMatch::Member(account.clone())));
        let asked = lookup();
        assert_eq!(
            find_linkable(&directory, &asked).await.unwrap(),
            None,
            "{account:?}"
        );
        assert!(recently_missed(asked.installation_id, asked.user));
    }
}

#[tokio::test]
async fn no_member_and_a_refusal_are_remembered_misses() {
    for answer in [
        DirectoryMatch::NoMember,
        DirectoryMatch::Refused("missing_scope".into()),
    ] {
        let directory = FakeDirectory::answering(Ok(answer.clone()));
        let asked = lookup();
        assert_eq!(
            find_linkable(&directory, &asked).await.unwrap(),
            None,
            "{answer:?}"
        );
        assert!(recently_missed(asked.installation_id, asked.user));
    }
}

#[tokio::test]
async fn a_retryable_fault_is_an_error_and_not_a_miss() {
    let directory = FakeDirectory::answering(Err("slack users.lookupByEmail: ratelimited".into()));
    let asked = lookup();
    let err = find_linkable(&directory, &asked)
        .await
        .expect_err("a fault a retry can fix must reach the caller");
    assert!(err.to_string().contains("ratelimited"), "got: {err}");
    assert!(
        !recently_missed(asked.installation_id, asked.user),
        "the retry must ask again"
    );
}

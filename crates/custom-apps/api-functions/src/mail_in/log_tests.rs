//! The list of messages as a whole, for any messages: whatever arrived, in
//! whatever order it was said and however small the page, a reader sees each
//! message once, in its last state, newest first.

use std::collections::BTreeMap;

use chrono::DateTime;
use oxy_custom_apps::storage::mail_log::{self, LogState};
use proptest::prelude::*;

use super::*;

fn a_state() -> impl Strategy<Value = LogState> {
    prop_oneof![
        Just(LogState::Held),
        Just(LogState::Rejected),
        Just(LogState::Discarded),
        (1_usize..12, "[a-f0-9]{8}").prop_map(|(nth, run_id)| LogState::Delivered { nth, run_id }),
    ]
}

/// Few distinct times and sources, so that messages share a millisecond and are
/// said of more than once.
fn what_was_said() -> impl Strategy<Value = Vec<(i64, u8, LogState)>> {
    prop::collection::vec((0i64..4, 0u8..6, a_state()), 0..24)
}

async fn read_whole(app: Uuid, limit: usize) -> Vec<(String, LogState)> {
    let mut seen = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let page = mail_log::page(app, &AppEnvironment::Staging, after.as_deref(), limit)
            .await
            .expect("a page");
        assert!(page.entries.len() <= limit);
        after = page.entries.last().map(|e| e.id.clone());
        seen.extend(page.entries.into_iter().map(|e| (e.id, e.state)));
        if !page.more {
            return seen;
        }
        assert!(after.is_some(), "more, and nothing to go on from");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn any_list_is_read_whole_once_each_and_newest_first(
        said in what_was_said(),
        limit in 1usize..9,
    ) {
        let dir = std::env::temp_dir().join(format!("oxy-mail-log-{}", Uuid::new_v4()));
        // SAFETY: nextest runs each test in its own process.
        unsafe {
            std::env::remove_var("OXY_CUSTOMER_APPS_STORAGE_S3_BUCKET");
            std::env::set_var("OXY_STATE_DIR", &dir);
        }
        let app = Uuid::new_v4();
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let mut last: BTreeMap<String, LogState> = BTreeMap::new();
        let seen = runtime.block_on(async {
            for (at, source, state) in &said {
                let at = DateTime::from_timestamp_millis(1_800_000_000_000 + at).unwrap();
                let id = input::mail_id(Some(&source.to_string()), at);
                let record = (state, b"{}".to_vec());
                mail_log::put(app, &AppEnvironment::Staging, &id, record).await.expect("said");
                last.insert(id, state.clone());
            }
            read_whole(app, limit).await
        });
        let _ = std::fs::remove_dir_all(&dir);

        let time = |id: &str| oxy_custom_apps::storage::held_mail::id_millis(id);
        prop_assert!(seen.is_sorted_by(|a, b| time(&a.0) >= time(&b.0)), "newest first");
        let listed: BTreeMap<String, LogState> = seen.iter().cloned().collect();
        prop_assert_eq!(listed.len(), seen.len(), "none twice");
        prop_assert_eq!(listed, last);
    }
}

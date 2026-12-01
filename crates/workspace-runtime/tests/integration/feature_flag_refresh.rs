//! The feature-flag cache's periodic refresh — the property that makes a flag
//! flip fleet-wide. Without it a PATCH reaches only the instance it lands on;
//! nothing else in the repo pins that a DB change propagates.

use std::time::Duration;

use oxy_feature_flags::{cache, is_enabled, store};

use crate::common;

/// The flag these cases flip: a registered on/off flag that defaults off. Which
/// one does not matter (it was `billing` until billing was removed); every case
/// is about the cache and the stored row, not about what the flag gates.
const FLAG: &str = oxy_feature_flags::APP_EVENTS;

/// A flag flipped in the DB — as a PATCH on ANOTHER instance would leave it —
/// reaches this process's cache within a refresh interval.
///
/// Drives the loop at 100ms via `OXY_FEATURE_FLAG_REFRESH_MS`, so the 15s
/// production default does not make this a 15s test. nextest's process-per-test
/// isolation is what makes setting that env var and touching the global cache
/// statics sound.
#[tokio::test]
async fn a_db_change_propagates_to_the_cache_via_the_refresh() {
    // Safety: nextest runs each test in its own process, so this env write and
    // the global cache below are not shared with any sibling. Set BEFORE `init`,
    // which reads the interval once at spawn.
    unsafe {
        std::env::set_var("OXY_FEATURE_FLAG_REFRESH_MS", "100");
    }

    // A migrated per-test DB, with `OXY_DATABASE_URL` pointed at it — which is
    // the pool `cache::init` and the refresh open, AND the connection this `db`
    // handle uses, so a row written here is the row the refresh reads.
    let db = common::test_db().await;

    // Fallible now: a failed load is fatal for serve, so the test asserts it
    // succeeded rather than silently proceeding on an unloaded cache (which
    // would make the pre-condition below pass for the wrong reason).
    cache::init(oxy::database::client::establish_connection)
        .await
        .expect("feature flag cache init");
    assert!(
        !is_enabled(FLAG),
        "cache loaded and the DB has no row for the flag, so it reads the default (off)"
    );

    // Another instance flips it on (its PATCH commits this row + updates ITS
    // cache; ours only sees the row).
    store::upsert(&db, FLAG, true)
        .await
        .expect("upsert the flag on");

    // Our cache still reads off until a refresh tick picks the row up.
    let mut flipped = false;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if is_enabled(FLAG) {
            flipped = true;
            break;
        }
    }
    assert!(
        flipped,
        "the refresh must propagate a DB change to this process — without it a \
         flag flip reaches only the instance the PATCH lands on"
    );
}

/// A row for a flag the registry no longer declares is ignored at load rather
/// than failing it: `oltp`, removed when per-org OLTP went always-on, and
/// `billing`, removed with billing, both still sit in staging and prod. A
/// failed load is fatal for serve, so choking on a leftover row would stop
/// every instance from booting.
#[tokio::test]
async fn a_row_for_a_removed_flag_does_not_break_the_load() {
    let db = common::test_db().await;
    for removed in ["oltp", "billing"] {
        store::upsert(&db, removed, true)
            .await
            .expect("upsert the leftover row");
    }

    cache::init(oxy::database::client::establish_connection)
        .await
        .expect("a leftover row must not fail the load");
    assert!(
        !is_enabled(FLAG),
        "the registered flag still reads its own value (default off)"
    );
    for removed in ["oltp", "billing"] {
        assert!(
            !is_enabled(removed),
            "{removed}: an unregistered key reads false, whatever its row says"
        );
    }
}

/// A failed load must be REPORTABLE — `cache::init` returns `Err`. That is the
/// property that lets `serve` `?` it and refuse to boot with every flag at an
/// unknown value; the regression it guards (init made infallible, so a process
/// could silently run on registry defaults) shipped one commit before it was
/// caught. Revert the `?` or widen the signature back and this fails.
#[tokio::test]
async fn a_failed_load_is_reported_so_serve_can_fail_fast() {
    // An invalid DSN, so the load fails deterministically and instantly. A
    // closed port would also fail, but "connection refused" is classified
    // transient and retried 8× with backoff (~seconds); a malformed URL fails
    // once on the same `establish_connection` path, proving the same property
    // without the wait. Process-per-test isolation makes this env write sound.
    unsafe {
        std::env::set_var("OXY_DATABASE_URL", "not-a-postgres-url");
    }
    assert!(
        cache::init(oxy::database::client::establish_connection)
            .await
            .is_err(),
        "a failed flag load must surface as Err — serve `?`s it rather than accept \
         requests with every flag at an unknown value"
    );
}

/// Before any init the cache is unloaded, and `is_enabled` returns the registry
/// default, whatever the stored row says. That is why `cache::init` is fallible:
/// an un-inited process would run with every flag at its default, so serve must
/// not serve until the load succeeds.
#[tokio::test]
async fn an_unloaded_cache_reads_the_registry_default() {
    // No `cache::init` in this (isolated) process: INITIALIZED stays false, so
    // reads fall through to the registry default.
    assert!(
        !is_enabled(FLAG),
        "an unloaded cache must read the registry default (off), the posture \
         serve avoids by treating init as fatal"
    );
}

/// A flag with rules keeps its kill switch inside `targeting` and writes the
/// `enabled` column as the registry default — what a binary that predates
/// targeting (one revert back) reads. So a revert sees a targeted flag as
/// untouched, never as on for every org. This build reads the rules back.
#[tokio::test]
async fn a_targeted_flag_reads_as_its_default_to_a_binary_without_targeting() {
    use oxy_feature_flags::targeting::{Fallthrough, Targeting};
    use oxy_feature_flags::{FlagContext, is_enabled_for, registry};

    let db = common::test_db().await;
    let def = registry::get(FLAG).expect("the flag is registered");
    let held_back = uuid::Uuid::new_v4();
    let targeting = Targeting {
        users: Default::default(),
        orgs: [(held_back, "off".to_string())].into(),
        fallthrough: Fallthrough::Variant {
            variant: "on".into(),
        },
        salt: None,
    };
    let row = store::write(&db, def, true, Some(&targeting))
        .await
        .expect("write the targeted flag");
    assert_eq!(
        row.enabled, def.default_enabled,
        "the legacy column must read the default while rules are set"
    );
    assert!(row.targeting.is_some());

    cache::init(oxy::database::client::establish_connection)
        .await
        .expect("feature flag cache init");
    assert!(is_enabled(FLAG), "everyone else gets on");
    assert!(
        !is_enabled_for(FLAG, &FlagContext::org(held_back)),
        "the held-back org gets off"
    );

    let cleared = store::upsert(&db, FLAG, false)
        .await
        .expect("a plain write clears the rules");
    assert!(cleared.targeting.is_none());
}

/// A binary one release back can flip the `enabled` column of a targeted flag, which
/// it believes is the switch. Its last write wins on roll-forward even when it put the
/// column back where it was (on, then off again during an incident), because the
/// document records the `updated_at` it was written with and the old write is later.
#[tokio::test]
async fn a_switch_an_older_binary_wrote_wins_on_roll_forward() {
    use oxy_feature_flags::registry;
    use oxy_feature_flags::targeting::{Fallthrough, Targeting};
    use sea_orm::ConnectionTrait;

    let db = common::test_db().await;
    let def = registry::get(FLAG).expect("the flag is registered");
    let targeting = Targeting {
        users: Default::default(),
        orgs: Default::default(),
        fallthrough: Fallthrough::Variant {
            variant: "on".into(),
        },
        salt: None,
    };
    store::write(&db, def, true, Some(&targeting))
        .await
        .expect("write the targeted flag");
    assert!(
        flag_switch(&db).await,
        "read back from Postgres, the document's own write is not mistaken for a later one"
    );

    // What the older binary's upsert does: set the column and `updated_at`, nothing else.
    for enabled in [true, false] {
        db.execute_unprepared(&format!(
            "UPDATE feature_flags SET enabled = {enabled}, updated_at = now() WHERE key = '{FLAG}'"
        ))
        .await
        .expect("older binary write");
    }
    assert!(
        !flag_switch(&db).await,
        "the admin's last choice on the older binary was off"
    );
}

/// The flag's kill switch as this binary reads the stored row.
async fn flag_switch(db: &sea_orm::DatabaseConnection) -> bool {
    let row = store::fetch(db, FLAG)
        .await
        .unwrap()
        .expect("the flag's row");
    store::decode(&row).enabled
}

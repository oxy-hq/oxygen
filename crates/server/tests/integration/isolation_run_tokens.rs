//! The isolated agent's run tokens over Postgres
//! (`oxy_server::isolation_run_tokens::PgRunTokens`): a token minted through
//! one store handle is accepted through another (two workers on one
//! database), its scope comes from the row, and it is dead once it expires or
//! its run is revoked.

use agentic_core::llm::LlmCallUsage;
use chrono::{Duration, Utc};
use oxy_server::isolation_run_tokens::{
    PgRunTokens, RunScope, TokenError, hash_token, mint, verify,
};
use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
use uuid::Uuid;

use crate::common::{Schema, fresh_db};

fn scope(run: &str) -> RunScope {
    RunScope {
        run_id: run.into(),
        org_id: Uuid::new_v4(),
        workspace_id: Uuid::new_v4(),
    }
}

fn usage(n: u64) -> LlmCallUsage {
    LlmCallUsage {
        model: "m".into(),
        failed: false,
        input_tokens: n,
        output_tokens: n * 2,
        cache_read_tokens: 1,
        cache_write_tokens: 1,
    }
}

#[tokio::test]
async fn a_token_minted_through_one_handle_is_read_through_another_and_ends_with_its_run() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let (worker_a, worker_b) = (PgRunTokens::over(db.clone()), PgRunTokens::over(db.clone()));
    let now = Utc::now();
    let s = scope("run-1");
    let token = mint(&*worker_a, &s, Duration::minutes(15), now)
        .await
        .unwrap();

    // The other worker finds the run, org and workspace in the row.
    let (hash, found) = verify(&*worker_b, &token, now).await.unwrap();
    assert_eq!(found, s);
    assert_eq!(hash, hash_token(&token));

    // Only the hash is stored: the token appears in no column.
    let hit = db
        .query_one_raw(Statement::from_string(
            DatabaseBackend::Postgres,
            format!(
                "SELECT count(*) AS n FROM isolation_run_tokens t WHERE t::text LIKE '%{token}%'"
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(hit.try_get::<i64>("", "n").unwrap(), 0);

    // Spend from both workers sums into the run's tally.
    worker_a.add_usage(&hash, &usage(10)).await.unwrap();
    worker_b.add_usage(&hash, &usage(5)).await.unwrap();
    let tally = worker_a.tally("run-1").await.unwrap();
    assert_eq!((tally.calls, tally.input, tally.output), (2, 15, 30));

    // Wrong, tampered and expired tokens are refused.
    assert_eq!(
        verify(&*worker_b, "oxrun_nope", now).await.unwrap_err(),
        TokenError::Unknown
    );
    assert_eq!(
        verify(&*worker_b, &token, now + Duration::minutes(15))
            .await
            .unwrap_err(),
        TokenError::Expired
    );

    // Revoked through one handle: dead on the other; another run's token lives.
    let other = mint(&*worker_a, &scope("run-2"), Duration::minutes(15), now)
        .await
        .unwrap();
    worker_a.revoke_run("run-1", now).await.unwrap();
    assert_eq!(
        verify(&*worker_b, &token, now).await.unwrap_err(),
        TokenError::Revoked
    );
    assert!(verify(&*worker_b, &other, now).await.is_ok());
    // The run's tally outlives its token.
    assert_eq!(worker_b.tally("run-1").await.unwrap().calls, 2);
}

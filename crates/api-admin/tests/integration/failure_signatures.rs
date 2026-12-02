//! The failure signature, run by the engine that runs it in production.
//!
//! `/admin/internal-jobs/failure-groups` groups failed jobs on a signature Postgres
//! computes (`signature_sql`), and the failure browser masks each job's error in
//! TypeScript (`maskError`) to find the jobs behind a cause. The two must agree to the
//! character, so both read one list of cases, `failureSignatures.fixtures.json` in the
//! web app: this side through Postgres's own regex engine, `failureCauses.test.ts` the
//! other. A pattern one engine reads differently fails here or there, not in prod.

use oxy_api_admin::internal_jobs::signature_sql;
use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

const FIXTURES: &str = "web-app/src/pages/admin/AdminInternalJobs/failureSignatures.fixtures.json";

#[tokio::test]
async fn postgres_masks_every_fixture_as_the_web_app_does() {
    let fixtures: serde_json::Value =
        serde_json::from_str(&crate::common::read_repo_file(FIXTURES)).expect("fixtures parse");
    let cases = fixtures["cases"].as_array().expect("cases");
    assert!(
        cases.len() >= 10,
        "the fixture list shrank: {}",
        cases.len()
    );

    let (db, _url) = crate::common::empty_db().await;
    let sql = format!("SELECT {} AS signature", signature_sql("$1::text"));
    let mut wrong = Vec::new();
    for case in cases {
        let input = case["input"].as_str().expect("input");
        let expected = case["signature"].as_str().expect("signature");
        let row = db
            .query_one_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                sql.clone(),
                [input.into()],
            ))
            .await
            .expect("signature query")
            .expect("one row");
        let got: String = row.try_get("", "signature").expect("signature column");
        if got != expected {
            wrong.push(format!(
                "{}:\n  expected {expected}\n  postgres {got}",
                case["fault"]
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

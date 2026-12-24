use std::sync::atomic::{AtomicUsize, Ordering};

use agentic_connector::{ExecutionResult, SqlDialect};

use super::*;

/// The text a person reads, exactly.
#[test]
fn a_refusal_says_what_to_do() {
    assert_eq!(
        Refusal::NoDatabases.to_string(),
        "failed to build agentic solver: no databases configured"
    );
    assert_eq!(
        Refusal::NoViews.to_string(),
        "semantic_only: true needs a semantic model, and this agent has no views; add views \
         to its context or drop semantic_only"
    );
    let none = Refusal::NoReadOnly {
        name: "sales".into(),
        product: "Snowflake".into(),
    };
    assert_eq!(
        none.to_string(),
        "This agent uses sales (Snowflake). Oxygen can only answer questions over a database it \
         can open read-only, and Snowflake isn't supported yet."
    );
    let refused = Refusal::NotReady {
        name: "sales".into(),
        verdict: "the role can write files".into(),
    };
    assert_eq!(
        refused.to_string(),
        "Oxygen couldn't confirm that sales is read-only: the role can write files"
    );
    let closed = Refusal::NoneOpened {
        names: vec!["sales".into(), "crm".into()],
    };
    assert_eq!(
        closed.to_string(),
        "Oxygen couldn't connect to sales, crm. Try again, and check the connection's settings \
         if it keeps failing."
    );
}

/// A read-only database whose checks answer with `answers` in turn, the last
/// one from then on, and are counted.
struct Answers {
    asked: AtomicUsize,
    answers: Vec<fn() -> Result<(), ConnectorError>>,
}

impl Answers {
    fn new(answers: Vec<fn() -> Result<(), ConnectorError>>) -> Self {
        Self {
            asked: AtomicUsize::new(0),
            answers,
        }
    }
}

#[async_trait::async_trait]
impl DatabaseConnector for Answers {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::Postgres
    }

    async fn execute_query(&self, _: &str, _: u64) -> Result<ExecutionResult, ConnectorError> {
        Ok(ExecutionResult::empty())
    }

    fn supports_read_only(&self) -> bool {
        true
    }

    async fn read_only_ready(&self) -> Result<(), ConnectorError> {
        let n = self.asked.fetch_add(1, Ordering::SeqCst);
        self.answers[n.min(self.answers.len() - 1)]()
    }
}

fn dropped() -> Result<(), ConnectorError> {
    Err(ConnectorError::ConnectionError("connection reset".into()))
}

/// How a pooled connection the server closed shows up: the statement fails.
fn stale() -> Result<(), ConnectorError> {
    Err(ConnectorError::query_failed("BEGIN READ ONLY", "closed"))
}

fn can_write() -> Result<(), ConnectorError> {
    Err(ConnectorError::Other("the role can write files".into()))
}

#[tokio::test(start_paused = true)]
async fn a_connection_error_is_tried_once_more() {
    for lost in [dropped, stale] {
        let blip = Answers::new(vec![lost, || Ok(())]);
        assert!(read_only("pg", &blip).await.is_ok());
        assert_eq!(blip.asked.load(Ordering::SeqCst), 2);
    }
    // Down for good: the person reads neither the host nor the check's SQL,
    // and the log keeps both.
    for (lost, cause) in [
        (dropped as fn() -> _, "connection reset"),
        (stale, "BEGIN READ ONLY"),
    ] {
        let down = Answers::new(vec![lost]);
        let why = read_only("pg", &down).await.unwrap_err();
        assert_eq!(
            why.to_string(),
            "Oxygen couldn't connect to pg. Try again, and check the connection's settings if \
             it keeps failing."
        );
        assert!(why.detail().contains(cause), "{}", why.detail());
        assert_eq!(down.asked.load(Ordering::SeqCst), 2, "once more, no loop");
    }
}

#[tokio::test(start_paused = true)]
async fn a_role_that_can_write_is_not_retried() {
    let role = Answers::new(vec![can_write, || Ok(())]);
    let why = read_only("pg", &role).await.unwrap_err().to_string();
    assert_eq!(
        why,
        "Oxygen couldn't confirm that pg is read-only: the role can write files"
    );
    assert_eq!(role.asked.load(Ordering::SeqCst), 1);
}

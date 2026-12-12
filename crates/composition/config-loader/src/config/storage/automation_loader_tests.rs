use super::*;

/// A file whose I/O step body does not decode is refused by both loaders, with the
/// reason, as it was before a bare `Task` read such a step leniently.
#[tokio::test]
async fn an_undecodable_step_is_refused_by_the_loaders() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("a.automation.yml"),
        "tasks:\n  - name: s\n    type: execute_sql\n    database: wh\n",
    )
    .expect("write");
    let storage = FsStorage::new(dir.path()).expect("storage");
    let err = storage
        .load_automation_config("a.automation.yml")
        .await
        .expect_err("refused");
    assert!(err.to_string().contains("execute_sql"), "{err}");
    let err = storage
        .load_automation_config_with_raw_variables("a.automation.yml")
        .await
        .expect_err("refused");
    assert!(err.to_string().contains("execute_sql"), "{err}");
}

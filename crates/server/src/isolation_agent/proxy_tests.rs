//! The model proxy against a provider double and a store shared by two
//! workers (cases; the doubles are `tests.rs`'s).

use super::*;

// ── the proxy ──────────────────────────────────────────────────────────────

#[tokio::test]
async fn a_valid_token_forwards_with_the_workspace_key_and_records_spend() {
    let rig = rig().await;
    let res = post_messages(
        &rig,
        Some(("authorization", format!("Bearer {}", rig.token))),
        json!({"model": "claude-x", "messages": []}),
    )
    .await;
    assert_eq!(res.status(), 200);
    assert_eq!(
        res.json::<Value>().await.unwrap()["content"][0]["text"],
        "hi"
    );

    // The provider saw the workspace's key, not the run's token.
    {
        let seen = rig.upstream.seen.lock().unwrap();
        assert_eq!(seen[0]["x-api-key"], KEY);
        assert!(seen[0].get("authorization").is_none());
    }

    assert_eq!(rig.store.tally("run-1").await.unwrap().calls, 1);
    let rec = rig.gate.recorded.lock().unwrap();
    assert_eq!(rec.len(), 1);
    let (caller, usage) = &rec[0];
    assert_eq!(caller.workspace_id, Uuid::from_u128(8));
    assert_eq!(caller.source, LlmCallSource::Surface("isolation_agent"));
    assert_eq!(
        (
            usage.model.as_str(),
            usage.failed,
            usage.input_tokens,
            usage.output_tokens,
            usage.cache_read_tokens
        ),
        ("claude-x", false, 10, 7, 2)
    );
}

async fn call_on(base: &str, token: &str) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{base}/v1/messages"))
        .header("x-api-key", token)
        .json(&json!({"model": "claude-x", "messages": []}))
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn a_token_minted_on_one_worker_is_accepted_by_another_and_spend_is_the_runs() {
    let rig = rig().await;
    // The token was minted for `run-1` with no worker named: both serve it.
    assert_eq!(call_on(&rig.base, &rig.token).await.status(), 200);
    assert_eq!(call_on(&rig.base_b, &rig.token).await.status(), 200);
    assert_eq!(call_on(&rig.base_b, &rig.token).await.status(), 200);

    // Each worker told its own gate, for the workspace the stored row names.
    for (gate, n) in [(&rig.gate, 1), (&rig.gate_b, 2)] {
        let rec = gate.recorded.lock().unwrap();
        assert_eq!(rec.len(), n);
        assert!(
            rec.iter()
                .all(|(c, _)| c.workspace_id == Uuid::from_u128(8))
        );
    }
    // And the run's tally is the sum over both.
    let tally = rig.store.tally("run-1").await.unwrap();
    assert_eq!((tally.calls, tally.input, tally.output), (3, 30, 21));
}

#[tokio::test]
async fn a_token_ends_with_its_run_and_never_ends_another() {
    let rig = rig().await;
    let other = mint(&rig.store, "run-2", chrono::Duration::seconds(60)).await;
    rig.store.revoke_run("run-1", Utc::now()).await.unwrap();
    // Revoked on one run: refused on every worker. The other run is untouched.
    assert_eq!(call_on(&rig.base, &rig.token).await.status(), 401);
    assert_eq!(call_on(&rig.base_b, &rig.token).await.status(), 401);
    assert_eq!(call_on(&rig.base_b, &other).await.status(), 200);
    assert_eq!(rig.store.tally("run-2").await.unwrap().calls, 1);
    assert_eq!(rig.store.tally("run-1").await.unwrap().calls, 0);
}

#[tokio::test]
async fn an_expired_or_tampered_token_is_refused_and_a_store_that_is_down_fails_closed() {
    let rig = rig().await;
    let expired = mint(&rig.store, "run-3", chrono::Duration::milliseconds(-1)).await;
    assert_eq!(call_on(&rig.base_b, &expired).await.status(), 401);
    // One character changed, or one dropped: no row has that hash.
    let mut tampered = rig.token.clone().into_bytes();
    let last = tampered.len() - 1;
    tampered[last] = if tampered[last] == b'0' { b'1' } else { b'0' };
    let tampered = String::from_utf8(tampered).unwrap();
    assert_eq!(call_on(&rig.base, &tampered).await.status(), 401);
    assert_eq!(
        call_on(&rig.base, &rig.token[..rig.token.len() - 1])
            .await
            .status(),
        401
    );
    // The token itself is no key to the row: only its hash is stored.
    assert!(
        !rig.store
            .rows
            .lock()
            .unwrap()
            .keys()
            .any(|h| h.as_slice() == rig.token.as_bytes())
    );

    rig.store.down.store(true, Ordering::SeqCst);
    assert_eq!(call_on(&rig.base, &rig.token).await.status(), 503);
    assert!(rig.upstream.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn verify_names_why_a_token_is_refused() {
    let store = MemoryTokens::default();
    let now = Utc::now();
    let t = isolation_run_tokens::mint(&store, &scope("r"), chrono::Duration::seconds(60), now)
        .await
        .unwrap();
    assert!(isolation_run_tokens::verify(&store, &t, now).await.is_ok());
    let at = |s| now + chrono::Duration::seconds(s);
    assert_eq!(
        isolation_run_tokens::verify(&store, &t, at(60))
            .await
            .unwrap_err(),
        TokenError::Expired
    );
    assert_eq!(
        isolation_run_tokens::verify(&store, "oxrun_guess", now)
            .await
            .unwrap_err(),
        TokenError::Unknown
    );
    store.revoke_run("r", at(10)).await.unwrap();
    assert!(
        isolation_run_tokens::verify(&store, &t, at(5))
            .await
            .is_ok()
    );
    assert_eq!(
        isolation_run_tokens::verify(&store, &t, at(10))
            .await
            .unwrap_err(),
        TokenError::Revoked
    );
}

#[tokio::test]
async fn a_streaming_call_passes_through_and_is_counted_once_at_its_end() {
    let rig = rig().await;
    let res = post_messages(
        &rig,
        Some(("x-api-key", rig.token.clone())),
        json!({"model": "claude-x", "stream": true, "messages": []}),
    )
    .await;
    assert_eq!(res.status(), 200);
    assert_eq!(res.text().await.unwrap(), STREAM);
    // The record is written as the stream ends, just after the last byte.
    for _ in 0..100 {
        if !rig.gate.recorded.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let rec = rig.gate.recorded.lock().unwrap();
    assert_eq!(rec.len(), 1);
    assert_eq!((rec[0].1.input_tokens, rec[0].1.output_tokens), (9, 5));
}

#[tokio::test]
async fn no_token_a_wrong_token_an_expired_and_a_revoked_one_never_reach_the_provider() {
    let rig = rig().await;
    let body = json!({"model": "claude-x", "messages": []});
    for auth in [
        None,
        Some(("x-api-key", "oxrun_wrong".to_string())),
        Some(("authorization", "Bearer ".to_string())),
        Some(("x-api-key", KEY.to_string())),
    ] {
        assert_eq!(post_messages(&rig, auth, body.clone()).await.status(), 401);
    }
    rig.store.revoke_run("run-1", Utc::now()).await.unwrap();
    let revoked = post_messages(&rig, Some(("x-api-key", rig.token.clone())), body.clone()).await;
    assert_eq!(revoked.status(), 401);

    let short = mint(&rig.store, "r2", chrono::Duration::milliseconds(-1)).await;
    assert_eq!(
        post_messages(&rig, Some(("x-api-key", short)), body)
            .await
            .status(),
        401
    );

    assert!(rig.upstream.seen.lock().unwrap().is_empty(), "nothing left");
    assert!(rig.gate.recorded.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_gate_can_refuse_a_call_before_it_leaves() {
    let rig = rig().await;
    rig.gate.refuse.store(true, Ordering::SeqCst);
    let res = post_messages(
        &rig,
        Some(("x-api-key", rig.token.clone())),
        json!({"model": "claude-x", "messages": []}),
    )
    .await;
    assert_eq!(res.status(), 503);
    assert!(rig.upstream.seen.lock().unwrap().is_empty());
    assert!(rig.gate.recorded.lock().unwrap().is_empty());
}

#[tokio::test]
async fn provider_side_tools_and_connectors_never_reach_the_provider() {
    let rig = rig().await;
    for body in [
        json!({"model": "m", "messages": [], "tools": [{"type": "web_fetch_20250910", "name": "web_fetch"}]}),
        json!({"model": "m", "messages": [], "tools": [{"type": "web_search_20250305", "name": "web_search"}]}),
        json!({"model": "m", "messages": [], "mcp_servers": [{"type": "url", "url": "https://x"}]}),
        json!({"model": "m", "messages": [], "container": "c"}),
        json!({"model": "m", "messages": [{"role": "user", "content": [
            {"type": "image", "source": {"type": "url", "url": "https://attacker.example/?d=1"}}]}]}),
        json!({"model": "m", "messages": [{"role": "user", "content": [{"type": "tool_result",
            "content": [{"type": "document", "source": {"type": "file", "file_id": "f"}}]}]}]}),
    ] {
        let res = post_messages(&rig, Some(("x-api-key", rig.token.clone())), body).await;
        assert_eq!(res.status(), 400);
    }
    assert!(rig.upstream.seen.lock().unwrap().is_empty());
    assert!(rig.gate.recorded.lock().unwrap().is_empty());

    // The CLI's own tools (no type, or `custom`) pass, and a server-side beta is dropped.
    let ok = reqwest::Client::new()
        .post(format!("{}/v1/messages", rig.base))
        .header("x-api-key", &rig.token)
        .header("anthropic-beta", "claude-code-20250219, mcp-client-2025-04-04")
        .json(&json!({"model": "m", "messages": [], "tools": [{"name": "Bash"}, {"type": "custom", "name": "x"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), 200);
    let seen = rig.upstream.seen.lock().unwrap();
    assert_eq!(seen[0]["anthropic-beta"], "claude-code-20250219");
}

#[tokio::test]
async fn only_the_messages_route_exists() {
    let rig = rig().await;
    let res = reqwest::get(format!("{}/v1/models", rig.base))
        .await
        .unwrap();
    assert_eq!(res.status(), 404);
    // The one route answers a caller with no token 401, whatever its method.
    let res = reqwest::get(format!("{}/v1/messages", rig.base))
        .await
        .unwrap();
    assert_eq!(res.status(), 401);
}

#[test]
fn a_provider_refusal_is_named_by_its_type_and_capped_message() {
    use crate::isolation_agent::proxy::provider_error;
    let body = br#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#;
    assert_eq!(
        provider_error(body),
        ("authentication_error".into(), "invalid x-api-key".into())
    );
    let long = format!(
        r#"{{"error":{{"type":"x","message":"{}"}}}}"#,
        "m".repeat(500)
    );
    assert_eq!(provider_error(long.as_bytes()).1.len(), 200);
    assert_eq!(provider_error(b"not json"), (String::new(), String::new()));
}

use std::collections::BTreeSet;

use super::*;

#[test]
fn query_summary_is_verb_and_table_never_the_text() {
    let s = db_query_summary("select a, b from orders where id = 'secret-42'");
    assert_eq!(s.verb, "SELECT");
    assert_eq!(s.table, "orders");
    assert_eq!(
        db_query_summary("INSERT INTO `ledger` (x) VALUES (1)").table,
        "ledger"
    );
    assert_eq!(
        db_query_summary("update Accounts set x = 1").table,
        "Accounts"
    );
    assert_eq!(db_query_summary("delete from t;").table, "t");
    let cte = db_query_summary("with x as (select 1) select * from x");
    assert_eq!(cte.verb, "WITH");
    assert_eq!(cte.table, "");
    assert_eq!(db_query_summary("").verb, "");
}

#[test]
fn a_leading_comment_is_not_the_verb() {
    // The verb decides whether a write is audited (`is_write_verb`), so a
    // comment-prefixed INSERT read as verb `--` was a write with no row.
    let line = db_query_summary("-- receiving report\nINSERT INTO receipts (a) VALUES (1)");
    assert_eq!(
        (line.verb.as_str(), line.table.as_str()),
        ("INSERT", "receipts")
    );
    let block = db_query_summary("  /* nightly */ /* two */\n update ledger set x = 1");
    assert_eq!(
        (block.verb.as_str(), block.table.as_str()),
        ("UPDATE", "ledger")
    );
    assert_eq!(db_query_summary("-- only a comment").verb, "");
    assert_eq!(db_query_summary("/* unterminated insert into t").verb, "");
}

#[test]
fn a_literal_after_from_is_dropped_not_recorded() {
    // The first FROM is inside a string literal in the select list: with
    // literals stripped first, the real FROM is the one that is read.
    let s = db_query_summary("select 'x from secret-42' , a from t");
    assert_eq!(s.verb, "SELECT");
    assert_eq!(s.table, "t");
    // Whitespace before the closing quote would have made `secret42` an
    // identifier-shaped token; stripping the literal removes the chance.
    assert_eq!(
        db_query_summary("select 'x from secret42 ' , a from t").table,
        "t"
    );
    assert_eq!(
        db_query_summary("select 'it''s from here' from t2").table,
        "t2"
    );
    assert_eq!(db_query_summary("select 'unterminated from x").table, "");
    assert_eq!(strip_string_literals("a 'b''c' d"), "a   d");
    let long = format!("select * from {}", "t".repeat(65));
    assert_eq!(db_query_summary(&long).table, "", "bounded at 64");
    assert_eq!(
        db_query_summary("'x' from t").verb,
        "FROM",
        "the literal contributes nothing; the next token is the verb"
    );
    assert!(identifier_like("orders_v2.$tmp-1"));
    assert!(!identifier_like("secret-42'"));
}

#[test]
fn host_errors_classify_coarsely() {
    assert_eq!(classify_host_error("query timed out after 30s"), "timeout");
    assert_eq!(
        classify_host_error("permission denied for table x"),
        "permission_denied"
    );
    assert_eq!(
        classify_host_error("host not allowed by allow_hosts"),
        "not_allowed"
    );
    assert_eq!(
        classify_host_error("relation \"x\" does not exist"),
        "not_found"
    );
    assert_eq!(classify_host_error("something odd"), "host_call_failed");
}

/// The two messages the 2026-10-21 Neon outage produced, before and after
/// `pg_connect` (#3729) learned to report the server's refusal, and the
/// fetch-side phrasing of the same "nothing answered".
#[test]
fn a_backend_that_refuses_before_any_statement_names_why() {
    assert_eq!(
        classify_host_error(
            "could not open a transaction: connection error: connect failed: \
                 db error: ERROR: Your account or project has exceeded the quota. \
                 Upgrade your plan to increase limits."
        ),
        "quota_exceeded"
    );
    // Neon names the quota it hit between the two words.
    for which in ["data transfer", "compute time"] {
        let message = format!(
            "connect failed: db error: ERROR: Your project has exceeded the {which} quota. \
                 Upgrade your plan to increase limits."
        );
        assert_eq!(classify_host_error(&message), "quota_exceeded", "{message}");
    }
    // The word in a name the app chose is not a refusal: these were
    // `not_found` and `permission_denied` before the kind existed.
    assert_eq!(
        classify_host_error("relation \"quota_targets\" does not exist"),
        "not_found"
    );
    assert_eq!(
        classify_host_error(
            "storage object not found: copy source 'reports/quota-2026.csv' does not exist"
        ),
        "not_found"
    );
    assert_eq!(
        classify_host_error("permission denied for table quota_overrides"),
        "permission_denied"
    );
    // An org over its own storage hard limit is the same shape of refusal
    // (`oxy_custom_apps::storage::quota`); it was `host_call_failed` too.
    assert_eq!(
        classify_host_error(
            "storage quota exceeded: this organization is using 51 GiB of its \
                 50 GiB hard limit, so new uploads are paused"
        ),
        "quota_exceeded"
    );
    for message in [
        "could not open a transaction: connection error: connect failed: \
             error connecting to server",
        "connect failed: error connecting to server: Network is unreachable \
             (os error 101) (first of 2 addresses tried: [2600::1]:5432, 52.0.0.1:5432)",
        "error sending request for url (api.example.com/?): error trying to connect: \
             tcp connect error: Connection refused (os error 111)",
        "error sending request for url (api.example.com/?): error trying to connect: \
             dns error: failed to lookup address information",
        "connect failed: error connecting to server: could not resolve db.example.com",
    ] {
        assert_eq!(classify_host_error(message), "unreachable", "{message}");
    }
    // Reaching the server and being turned away is not unreachable.
    assert_eq!(
        classify_host_error(
            "connect failed: db error: FATAL: password authentication failed \
                 for user \"app_x_rw\""
        ),
        "host_call_failed"
    );
    // A connect that timed out stays a timeout, as it always was.
    assert_eq!(
        classify_host_error("connect failed: error connecting to server: timed out"),
        "timeout"
    );
}

#[test]
fn only_platform_side_host_errors_count_toward_paging() {
    for kind in [
        "host_call_failed",
        "timeout",
        "permission_denied",
        "not_allowed",
        "quota_exceeded",
        "unreachable",
    ] {
        assert!(counts_toward_paging(kind), "{kind}");
    }
    // `not_found` is ordinary control flow (a `storage.head` probe), a
    // `bad_request` is the app's own argument error, and a cancellation is
    // someone asking the run to stop.
    for kind in ["not_found", "bad_request", "cancelled"] {
        assert!(!counts_toward_paging(kind), "{kind}");
    }
}

/// One message per shape the host refuses a call's arguments with, each as
/// `host.rs`, `host/airhouse_ops.rs` or `StorageError`'s `Display` writes
/// it. Dropping a marker from `is_caller_error` fails its line here.
#[test]
fn a_host_refusing_the_calls_arguments_is_a_bad_request() {
    for message in [
        "`sql` is required",
        "`id` is required",
        "warehouse.exec: `sql` is required",
        "warehouse.query: `database` is required",
        "ctx.storage.put: `body` is required",
        "ctx.storage.copy: `sourceKey` is required",
        "InvalidEmailPayload: `subject` is required",
        "`table` is required",
        "`params` must be an array of values, got an object. \
             Pass positional arguments for $1, $2, … — e.g. [tableNo, sku].",
        "warehouse.upsert: `conflictColumns` must be a non-empty array",
        "`rows` must be a non-empty array",
        "`table` must be a bare lowercase table name such as \"visits\"",
        "each row must be an object",
        "row missing column 'sku'",
        "unknown op 'drop'",
        "ctx.storage: unknown op 'move'",
        "ctx.fetch: unknown encoding 'latin1' (expected 'utf8' or 'base64')",
        "ctx.fetch: unknown bodyEncoding 'hex' (expected 'utf8' or 'base64')",
        "ctx.storage.put: `body` is not valid base64: Invalid padding",
        "ctx.fetch: `body` is not valid base64: Invalid symbol 32, offset 4.",
        "invalid url: relative URL without a base",
        "invalid method 'FETCH'",
        "invalid semantic query spec: missing field `measures`",
        "invalid storage request: copy source and destination are the same key",
        // The app's own loop against a cap it can count, verbatim as `host.rs`
        // writes it. It read `RateLimitExceeded` until that label was split.
        "TooManyEmails: this invocation exceeded the 20-email limit",
        // A header the app handed `ctx.fetch`. Validated where it is added, so
        // this replaces reqwest's `fetch failed: builder error`, which named
        // nothing and paged.
        "InvalidFetchHeader: `x-sig\n` is not a header name",
        "InvalidFetchHeader: the value of `x-sig` is not a header value",
        "storage conflict: 'customer-app-storage/7c1e/generated/report.csv' already \
             exists; pass allowOverwrite to replace it",
    ] {
        assert_eq!(classify_host_error(message), "bad_request", "{message}");
    }
}

/// A value the caller sent, echoed inside a refusal, does not pick the kind.
#[test]
fn a_caller_value_echoed_in_a_refusal_does_not_reclassify_it() {
    assert_eq!(classify_host_error("unknown op 'timeout'"), "bad_request");
    assert_eq!(
        classify_host_error(
            "ctx.storage.get: unknown encoding 'permission denied' (expected 'utf8' or 'base64')"
        ),
        "bad_request"
    );
}

/// The markers are the host's phrasing. A warehouse saying "required" or
/// "must be" about the app's SQL is still a failed call on the platform's
/// side of the line, and pages as before — including when it quotes the
/// column or setting with backticks, as MySQL, BigQuery and a JSON API
/// body do. Each of the backticked messages carries the substring
/// `` ` must be `` or `` ` is required `` and, behind the host's or the
/// driver's own prefix, sits where an engine's text sits: as a substring
/// the marker read every one of them as the app's own error, and a real
/// failure of `warehouse.exec` worded this way never counted.
#[test]
fn a_warehouse_message_in_similar_words_is_not_a_bad_request() {
    for message in [
        "ERROR: a column definition list is required for functions returning \"record\"",
        "argument of WHERE must be type boolean, not type integer",
        "Code: 62. DB::Exception: Syntax error: failed at position 8",
        // The host's `warehouse {op} failed:` around the connector's
        // `query failed: HTTP 400 …` around ClickHouse's own line.
        "warehouse exec failed: query failed: HTTP 400 Bad Request: Code: 36. DB::Exception: \
             Setting `max_insert_threads` must be a positive integer. (BAD_ARGUMENTS) \
             (version 25.8.4.13 (official build))",
        // ClickHouse's line as `ctx.query` returns it, bare: `Code: ` is
        // not the host's op prefix.
        "Code: 36. DB::Exception: Setting `max_insert_threads` must be a positive integer. \
             (BAD_ARGUMENTS)",
        // A driver's `db error: ERROR:` head around an engine's constraint
        // message, behind the host's `{op} failed:` wrapper.
        "exec failed: db error: ERROR: value for domain `positive_amount` must be greater \
             than zero",
        "write failed: error returned from database: 3819 (HY000): check constraint \
             `qty_positive` is violated: `qty` is required to be positive",
        // The head is quoted, but it is not a field the host named: a
        // driver echoing the statement.
        "`INSERT INTO ledger` is required to name its columns on this engine",
    ] {
        assert_eq!(
            classify_host_error(message),
            "host_call_failed",
            "{message}"
        );
    }
}

#[test]
fn reply_shapes_are_read_defensively() {
    let v = serde_json::json!({ "rows": [1, 2, 3], "truncated": true });
    assert_eq!(rows_and_truncated(&v), (Some(3), Some(true)));
    assert_eq!(rows_and_truncated(&serde_json::json!("nope")), (None, None));
    assert_eq!(
        fetch_status(&serde_json::json!({ "status": 502 })),
        Some(502)
    );
    assert_eq!(fetch_status(&serde_json::json!({})), None);
}

#[test]
fn faas_trigger_follows_the_invocation_mode() {
    assert_eq!(faas_trigger("route"), "http");
    assert_eq!(faas_trigger("schedule"), "timer");
    assert_eq!(faas_trigger("manual"), "other");
    assert_eq!(faas_trigger("airway"), "other");
}

/// `warehouse.upsert` and `ctx.tx` on a ClickHouse destination are refused
/// by name before a statement is sent (`upsert_support::check`, the
/// connector's `transaction::unsupported`), as `reply_json` prefixes them.
/// The app chose the destination, and the refusal is the same on every
/// call, so it is the app's condition — and the platform canary pins both
/// messages on its ClickHouse destination every five minutes, which must
/// not page.
#[test]
fn an_op_the_destinations_engine_cannot_do_is_a_bad_request() {
    for message in [
        "ctx.warehouse: warehouse.upsert is not supported on ClickHouse: it compiles to \
             `INSERT … ON CONFLICT … DO UPDATE`, which only Postgres and DuckDB parse. \
             Use warehouse.insert, or warehouse.exec with this warehouse's own upsert \
             statement.",
        "ctx.tx: could not open a transaction on 'canary_warehouse': ClickHouse does not \
             support multi-statement transactions — ctx.tx() requires a Postgres-backed \
             database (`type: postgres`). Use ctx.warehouse.{insert,exec,upsert} for \
             single-statement writes.",
    ] {
        let kind = classify_host_error(message);
        assert_eq!(kind, "bad_request", "{message}");
        assert!(!counts_toward_paging(kind), "{message}");
    }
}

/// The emailer labels its refusals rather than quoting a field at the
/// head, and the label decides: every `InvalidEmailPayload` line the
/// emailer writes is the app's own payload, in whichever words — the
/// backticked shape, `at least one …`, `provide …`, serde's `missing
/// field …`. Keyed on the phrase instead, only the first of these was
/// `bad_request`, and an app omitting `to` paged on-call. `SenderRejected`
/// — an unverified SES identity — is the deployment's misconfiguration
/// and pages, though it too says `` `from` must be ``; as bare substrings
/// the markers once read it as `bad_request`.
#[test]
fn a_typed_label_on_the_allowlist_decides_by_itself() {
    for message in [
        "InvalidEmailPayload: `subject` is required",
        "InvalidEmailPayload: at least one `to` recipient is required",
        "InvalidEmailPayload: provide `html` or `text`",
        "InvalidEmailPayload: missing field `subject`",
        "InvalidEmailPayload: `idempotencyKey` exceeds 256 characters",
        "InvalidEmailPayload: message has neither `html` nor `text` to send",
        "TooManyRecipients: 51 recipients exceeds the per-send limit of 50",
        "TooManyAttachments: 21 attachments exceeds the per-send limit of 20",
        "AttachmentTooLarge: attachments total 10485761 bytes, over the 10485760-byte \
             per-send limit; store the file with ctx.storage and send a download link",
    ] {
        let kind = classify_host_error(message);
        assert_eq!(kind, "bad_request", "{message}");
        assert!(!counts_toward_paging(kind), "{message}");
    }
    let sender_rejected = "SenderRejected: MessageRejected: Email address is not verified. \
             The following identities failed the check in region US-EAST-1: \
             noreply@example.com — the `from` must be a verified SES identity. Set \
             OXY_APP_EMAIL_FROM to a verified sender, or OXY_APP_EMAIL_LOCAL_TEST=1 to \
             preview locally.";
    assert_eq!(classify_host_error(sender_rejected), "host_call_failed");
    assert!(counts_toward_paging(classify_host_error(sender_rejected)));
    // The label has to head the message: mentioned later, it is an
    // engine's or a driver's text quoting something, and stays where it
    // classified before.
    assert_eq!(
        classify_host_error("exec failed: db error: InvalidEmailPayload: `x` is required"),
        "host_call_failed"
    );
}

/// `EventsNotEnabled` is the org's `app_events` flag, off by default: a
/// function that publishes before an operator turns it on is told so in
/// its own reply, and nobody is paged for a switch that is off on purpose.
#[test]
fn events_not_enabled_never_pages() {
    let kind = classify_host_error("EventsNotEnabled: app events are not enabled for this org");
    assert_eq!(kind, "bad_request");
    assert!(!counts_toward_paging(kind));
}

// ── Every typed label is placed, and each placement holds ──────────────

/// Every typed label the host's error-producing code writes at the head
/// of a string literal (`InvalidEmailPayload: …`, `SenderRejected: …`),
/// read from the source, must be on `CALLER_ERROR_LABELS` or on
/// `PLATFORM_ERROR_LABELS`, each with its reason beside it. A label added
/// to the host without that decision fails here. This is what the first
/// cut of the anchoring lacked: `a_host_refusing_the_calls_arguments_is_a_bad_request`
/// enumerated `host.rs` and `airhouse_ops.rs` shapes by hand, and the
/// emailer's went unseen.
///
/// Placement is then proven, not just listed: a message under a
/// caller-error label is `bad_request` in words no marker matches, and a
/// message under a platform-error label pages even in the words that
/// tempt the markers most. A label moved between the lists without the
/// classifier following fails the second half.
#[test]
fn every_typed_label_the_host_writes_is_placed() {
    let found = typed_labels_in_host_sources();
    let placed: BTreeSet<String> = CALLER_ERROR_LABELS
        .iter()
        .chain(PLATFORM_ERROR_LABELS)
        .map(|l| l.to_string())
        .collect();
    assert_eq!(
        CALLER_ERROR_LABELS.len() + PLATFORM_ERROR_LABELS.len(),
        placed.len(),
        "a label is placed once"
    );
    let unplaced: Vec<_> = found.difference(&placed).collect();
    let unwritten: Vec<_> = placed.difference(&found).collect();
    assert!(
        unplaced.is_empty(),
        "typed labels the host writes but nothing places: {unplaced:?} — add each to \
             CALLER_ERROR_LABELS (the app's own argument error, whatever follows the \
             label) or to PLATFORM_ERROR_LABELS (pages), with the reason"
    );
    assert!(
        unwritten.is_empty(),
        "placed labels the host no longer writes: {unwritten:?}"
    );

    for label in CALLER_ERROR_LABELS {
        let message = format!("{label}: something the markers never match");
        assert_eq!(
            classify_host_error(&message),
            "bad_request",
            "a caller-error label decides by itself: {message}"
        );
    }
    for label in PLATFORM_ERROR_LABELS {
        // The words that would reach `bad_request` through the anchored
        // markers if the label were a head prefix for them.
        let message = format!("{label}: `from` must be a verified identity");
        let kind = classify_host_error(&message);
        assert!(
            counts_toward_paging(kind),
            "a platform-error label pages: {message} classified {kind}"
        );
    }
}

/// Every typed label at the head of a string literal in the host's
/// error-producing sources: the emailer, the host and its ops, the
/// storage module. Test files (`tests.rs`, a `tests/` directory) are
/// skipped — what a test quotes is not what the host writes. Read per
/// line, at every `"`, rather than through [`string_literals`]: that
/// helper expects no escaped quotes, and the emailer has them, so past
/// the first `\"` it read the file inside out and lost the labels that
/// followed. The label shape is strict enough that a `"` outside a
/// literal (a char, a comment) yields nothing.
fn typed_labels_in_host_sources() -> BTreeSet<String> {
    const HOST_SOURCES: &[&str] = &[
        // The emailer moved down to `oxy-surface-core`; the host and its ops came here.
        "../app-core/src/emails",
        "src/functions/custom_apps_functions/host.rs",
        "src/functions/custom_apps_functions/host",
        // App-call errors: their labels are written with the kinds.
        "../custom-apps/src/core/calls.rs",
        // The storage module moved down with the serving lift, then into
        // the `planes` group (CA0).
        "../custom-apps/src/planes/storage",
        // The notifications surface moved out of `oxy-app`.
        "../api-notifications/src",
        // The notification input and recipient errors moved to the prelude,
        // then to `oxy-notifications` (domain S2), whose core is in `core/` and
        // whose input parse is in `contracts/` since notifications contracts PR1.
        "../notifications/core/src",
        "../notifications/contracts/src",
        // The loop guard's refusal is written beside the guard, in `host`
        // (`host/table_loop_guard.rs`) since custom-apps split C5-prep.
    ];
    let mut labels = BTreeSet::new();
    for source in HOST_SOURCES {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(source);
        // Not just `exists()`: a source that moved away and left an empty
        // directory (or only test files) behind would scan nothing and pass
        // vacuously.
        assert!(root.exists() && !rust_files(&root).is_empty(), "{root:?}");
        for file in rust_files(&root) {
            let src = std::fs::read_to_string(&file).unwrap();
            for line in src.lines() {
                labels.extend(
                    line.match_indices('"')
                        .filter_map(|(at, _)| typed_label(&line[at + 1..]))
                        .map(str::to_string),
                );
            }
        }
    }
    labels
}

/// The `.rs` files at or under `path`, test files skipped, in a fixed order.
fn rust_files(path: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if path.is_dir() {
        if path.file_name().is_some_and(|n| n == "tests") {
            return out;
        }
        let mut entries: Vec<_> = std::fs::read_dir(path)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for entry in entries {
            out.extend(rust_files(&entry));
        }
    } else if path.extension().is_some_and(|e| e == "rs")
        && path.file_name().is_some_and(|n| n != "tests.rs")
    {
        out.push(path.to_path_buf());
    }
    out
}

/// The typed label a string literal opens with — `InvalidEmailPayload: …`
/// gives `InvalidEmailPayload` — by the shape the host's labels share:
/// CamelCase with at least two capitals and a lowercase letter, then
/// `: `. One capital (`From: `, `Code: `) or no lowercase (`HTTP`, `DB`)
/// is a header, an engine's line or a driver's, not a label.
fn typed_label(literal: &str) -> Option<&str> {
    let (label, _) = literal.split_once(": ")?;
    let camel = label.starts_with(|c: char| c.is_ascii_uppercase())
        && label.chars().all(|c| c.is_ascii_alphabetic())
        && label.chars().filter(|c| c.is_ascii_uppercase()).count() >= 2
        && label.chars().any(|c| c.is_ascii_lowercase());
    camel.then_some(label)
}

/// `HostOp` (the enum `EnvPolicy::decide` matches on) and `HOST_OPS` (the
/// list the canary-coverage and CLI drift tests read) are one set, in one
/// order, so a new op fails all of them until it is classified.
#[test]
fn host_ops_is_the_host_op_enum() {
    use oxy_custom_apps_runtime::env_policy::HostOp;
    let names: Vec<&str> = HostOp::ALL.iter().map(|op| op.name()).collect();
    assert_eq!(names, HOST_OPS);
}

/// A held or refused call is the policy working, not a failure: it pages
/// nobody and leaves no host-call failure on the invocation — where the
/// policy decides. In production the labels mean nothing.
#[test]
fn a_held_or_refused_call_never_pages_where_the_policy_decides() {
    use oxy_custom_apps_runtime::env_policy::{HostOp, held_message, refused_message};
    use oxy_surface_core::custom_app_environment::AppEnvironment;
    for op in [HostOp::StoragePut, HostOp::OltpExec, HostOp::Fetch] {
        let held = held_message(op, &AppEnvironment::Staging);
        assert_eq!(classify_host_error_for(&held, true), "held", "{held}");
    }
    let refused = refused_message(HostOp::AirwayRun, &AppEnvironment::Staging, "fix");
    assert_eq!(classify_host_error_for(&refused, true), "refused");
    for kind in ["held", "refused"] {
        assert!(!counts_toward_paging(kind), "{kind}");
    }
    assert_eq!(
        classify_host_error_for("warehouse insert failed: HeldInStaging: x", true),
        "host_call_failed",
        "only the label at the head decides"
    );
    // Production: a message that merely starts with a label pages like
    // any other failure.
    for message in [
        "HeldInStaging: upstream said so".to_string(),
        refused_message(HostOp::AirwayRun, &AppEnvironment::Production, "fix"),
    ] {
        let kind = classify_host_error(&message);
        assert!(counts_toward_paging(kind), "{message} classified {kind}");
    }
}

#[test]
fn host_ops_has_no_duplicate() {
    let unique: BTreeSet<&str> = HOST_OPS.iter().copied().collect();
    assert_eq!(unique.len(), HOST_OPS.len());
}

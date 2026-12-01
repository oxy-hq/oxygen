//! Pure helpers behind the per-host-op spans in `runtime::run` — what a
//! `ctx.query` / `ctx.fetch` / … is allowed to say about itself on the
//! platform trace.
//!
//! The rule for every attribute here: shape, never payload. A query summary
//! is a verb and a table, not the SQL (which can embed literals from user
//! input); a fetch target is a scheme, host and port, not the URL (which is
//! where API keys travel as query strings). The tenant's own store already
//! holds the content behind the app-admin gate; the operator store gets the
//! timing and the type of failure.

/// The `tracing` target of every host-op span. Platform-only: the product
/// `SpanCollectorLayer` collects every span at its level with no name filter,
/// so without this a function looping 200 queries would write 200 span rows
/// per invocation into the tenant-facing store — a store the docs describe as
/// "agent/automation spans only". `oxy_observability::observability_filter`
/// switches this target off; the OTLP trace layer keeps it.
pub(super) const HOST_CALL_TARGET: &str = "oxy::host_call";

pub(super) use super::write_record::identifier_like;

/// The first verb and the first table of a SQL text, for `db.operation.name`
/// and `db.collection.name`. Best-effort on a whitespace scan — a CTE reads
/// as `WITH` with no table, which is honest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct QuerySummary {
    pub verb: String,
    pub table: String,
}

/// `sql` past any leading whitespace, `-- …` line comments and `/* … */` block
/// comments, so the verb is the statement's first keyword rather than `--`. An
/// unterminated block comment leaves nothing.
fn skip_leading_comments(sql: &str) -> &str {
    let mut rest = sql.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("--") {
            rest = after.split_once('\n').map_or("", |(_, next)| next);
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, next)| next);
        } else {
            return rest;
        }
        rest = rest.trim_start();
    }
}

/// Replace every single-quoted string literal (`''` escapes included) with a
/// space, so a keyword inside a literal — `select 'x from secret' …` — is
/// never mistaken for the real one. Unterminated literals swallow the rest.
pub(super) fn strip_string_literals(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\'' {
            out.push(c);
            continue;
        }
        out.push(' ');
        loop {
            match chars.next() {
                None => return out,
                Some('\'') if chars.peek() == Some(&'\'') => {
                    chars.next();
                }
                Some('\'') => break,
                Some(_) => {}
            }
        }
    }
    out
}

pub(super) fn db_query_summary(sql: &str) -> QuerySummary {
    let sql = strip_string_literals(skip_leading_comments(sql));
    let tokens: Vec<&str> = sql
        .split(|c: char| c.is_whitespace() || c == '(' || c == ')' || c == ';' || c == ',')
        .filter(|t| !t.is_empty())
        .collect();
    let verb = tokens
        .first()
        .map(|t| t.to_ascii_uppercase())
        .unwrap_or_default();
    let after = |keyword: &str| -> Option<String> {
        tokens
            .iter()
            .position(|t| t.eq_ignore_ascii_case(keyword))
            .and_then(|i| tokens.get(i + 1))
            .map(|t| t.trim_matches(|c| c == '`' || c == '"').to_string())
    };
    let table = match verb.as_str() {
        "SELECT" | "DELETE" => after("FROM"),
        "INSERT" | "REPLACE" => after("INTO"),
        "UPDATE" => tokens.get(1).map(|t| t.to_string()),
        "CREATE" | "DROP" | "ALTER" | "TRUNCATE" => after("TABLE"),
        _ => None,
    }
    .unwrap_or_default();
    let keep = |s: String| {
        if identifier_like(&s) {
            s
        } else {
            String::new()
        }
    };
    QuerySummary {
        verb: keep(verb),
        table: keep(table),
    }
}

/// Where a `ctx.fetch` goes — never the path or query. The parser lives in
/// `url_shape`, which compiles in every configuration, because the failure
/// fingerprint reads a URL's host by the same rule and this module is gated
/// with the runtime. Handed on from here so a span's attributes still come
/// from one place.
pub(super) use super::url_shape::fetch_target;

/// `classify_host_error_for` on a production host, where no label is the
/// environment policy's.
#[cfg(test)]
pub(super) fn classify_host_error(message: &str) -> &'static str {
    classify_host_error_for(message, false)
}

/// `error.type` for a failed host op, from the message the host returned.
/// Coarse on purpose: these become a HyperDX facet, and a facet with one
/// value per distinct message is no facet.
///
/// `bad_request` is decided first: the host composes those messages itself,
/// and some of them echo a value the caller sent (`unknown op '<op>'`,
/// `unknown encoding '<encoding>'`), which must not get to pick the kind.
///
/// `quota_exceeded` and `unreachable` name the two ways a backend refuses
/// before any statement runs. They were `host_call_failed`, and on 2026-10-21
/// that hid a Neon project over its quota behind thirteen pages that each said
/// `threw` and named no cause: finding it took a `psql` session with the app's
/// own credential. A connect that timed out stays `timeout`, as it was.
///
/// `environment_labels` is whether the host's environment policy decides —
/// outside production, or a production run refused for reading a branch. Only
/// there is a `HeldInStaging` / `EnvironmentRefused` label the policy's own: a
/// call it held or refused did what it was built to do, neither the app's
/// error nor the platform's, and never a page. Anywhere else the label means
/// nothing and the message classifies as any other, so a production failure
/// always pages.
pub(super) fn classify_host_error_for(message: &str, environment_labels: bool) -> &'static str {
    if environment_labels && let Some(kind) = environment_decision_kind(message) {
        return kind;
    }
    let m = message.to_ascii_lowercase();
    if is_caller_error(&m) {
        "bad_request"
    } else if is_quota_refusal(&m) {
        "quota_exceeded"
    } else if m.contains("timed out") || m.contains("timeout") || m.contains("deadline") {
        "timeout"
    } else if is_unreachable(&m) {
        "unreachable"
    } else if m.contains("permission") || m.contains("denied") || m.contains("forbidden") {
        "permission_denied"
    } else if m.contains("not allowed") || m.contains("blocked") || m.contains("capability") {
        "not_allowed"
    } else if m.contains("not found") || m.contains("does not exist") || m.contains("no such") {
        "not_found"
    } else if m.contains("cancel") {
        "cancelled"
    } else {
        "host_call_failed"
    }
}

/// `held` / `refused` for a message `env_policy` wrote, matched on its label
/// at the head, case and all — the labels are the policy's own constants.
fn environment_decision_kind(message: &str) -> Option<&'static str> {
    use super::env_policy::{HELD_LABEL, REFUSED_LABEL};
    let label = message.split_once(": ").map(|(head, _)| head)?;
    if label == HELD_LABEL {
        Some("held")
    } else if label == REFUSED_LABEL {
        Some("refused")
    } else {
        None
    }
}

/// A backend turned the call away for a quota or a plan limit, read from the
/// refusal's own phrasing and never from the bare word: `quota` alone also
/// matched the names an app chooses and the host echoes back — a missing
/// table `quota_targets`, a storage key `reports/quota-2026.csv` — and paged
/// an ordinary `not_found` as `quota_exceeded`. Neon says `exceeded the
/// quota` and names the one it hit in between (`exceeded the data transfer
/// quota`, `exceeded the compute time quota`); the storage hard limit
/// (`oxy_custom_apps::storage::quota`) says `storage quota exceeded`.
fn is_quota_refusal(m: &str) -> bool {
    m.contains("quota exceeded")
        || m.match_indices("exceeded the ").any(|(at, head)| {
            m[at + head.len()..]
                .split_whitespace()
                .take(4)
                .any(|word| word.trim_end_matches(['.', ',', ';', ':']) == "quota")
        })
}

/// The connection never opened: nothing answered at the address, or the name
/// did not resolve. Read from the phrasing of the two clients behind the host
/// ops — `tokio-postgres` (`error connecting to server`, which is also how
/// `agentic-connector`'s `pg_connect` reports an address it could not reach)
/// and `reqwest`/`hyper` (`dns error`, `connection refused`). Not
/// `connect failed`: that prefix also carries a server's refusal after the
/// connection opened, and an authentication failure is not this.
fn is_unreachable(m: &str) -> bool {
    [
        "error connecting to server",
        "connection refused",
        "network is unreachable",
        "no route to host",
        "could not resolve",
        "failed to lookup address",
        "dns error",
    ]
    .iter()
    .any(|marker| m.contains(marker))
}

/// The host refused the call's arguments before doing anything with them: a
/// field missing or of the wrong shape, an op or encoding off its list, a
/// `storage.copy` onto a key that exists without `allowOverwrite`. The app
/// sent that, so it is the app's to fix, and it fails the same way on every
/// call — an app using `AlreadyExists` as its put-if-absent idiom would
/// otherwise clear the paging threshold by itself.
///
/// The same holds for an op the destination's engine cannot do at all:
/// `warehouse.upsert` on a warehouse with no `ON CONFLICT`
/// (`upsert_support::check`), `ctx.tx` on one with no transactions (the
/// connector's `transaction::unsupported`). Both are refused by name before a
/// statement is sent, on every call, by the app's choice of destination —
/// deterministic given the connector the destination resolved to. That
/// resolution is platform state, read from the compiled workspace, so these
/// two markers are the one place this list can swallow a platform fault: a
/// regression that resolved a Postgres destination to a non-transactional
/// connector would fail every `ctx.tx` with this message and page nobody. The
/// trade is taken because the platform canary pins both refusals on its
/// ClickHouse destination every five minutes, and the alternative is a
/// guaranteed page for its own contract check on every run.
///
/// The host returns errors as plain strings, with no caller-vs-platform
/// distinction to read, so this reads the host's own phrasing (`host.rs`,
/// `host/airhouse_ops.rs`, `StorageError`'s `Display`) by two separate paths:
///
/// - a **typed label** at the head of the message decides by itself. The
///   emailer labels every refusal it composes (`InvalidEmailPayload: …`,
///   `TooManyRecipients: …`), and a label on [`CALLER_ERROR_LABELS`] is the
///   app's own argument error whatever phrasing follows it — serde's
///   `missing field …`, `at least one \`to\` recipient is required`,
///   `provide \`html\` or \`text\``. Matching those on their wording made
///   every phrasing but one page on an app's own bad arguments;
/// - the **phrase markers**, for the host code that emits no label: one
///   marker per shape, each as the host writes it. The two shapes that quote a
///   field name — `` `field` is required `` and `` `field` must be … `` — are
///   matched where the host writes them, at the head of the message
///   ([`is_argument_refusal`]), because an engine quotes identifiers with
///   backticks too and its text could carry either phrase.
///
/// `m` is the lowercased message.
fn is_caller_error(m: &str) -> bool {
    const MARKERS: &[&str] = &[
        "each row must be an object",
        "row missing column '",
        "unknown op '",
        "unknown encoding '",
        "unknown bodyencoding '",
        "is not valid base64",
        "invalid url:",
        "invalid method '",
        "invalid semantic query spec:",
        "invalid storage request:",
        "storage conflict:",
        "warehouse.upsert is not supported on",
        "does not support multi-statement transactions",
    ];
    has_caller_error_label(m)
        || is_argument_refusal(m)
        || MARKERS.iter().any(|marker| m.contains(marker))
}

/// The message opens with a label from [`CALLER_ERROR_LABELS`], as the host
/// writes one: the label, then `: `. The first `: ` ends the label, so a
/// message that merely mentions one later — an engine's text quoting a
/// header, say — does not read as it.
fn has_caller_error_label(m: &str) -> bool {
    m.split_once(": ")
        .is_some_and(|(label, _)| is_caller_error_label(label))
}

/// The host refusing a field of the call's arguments — `` `sql` is required ``,
/// `` `rows` must be a non-empty array `` — matched as the host writes it and
/// nowhere else: the quoted field heads the message, after at most one
/// prefix of the host's own, the op's dotted name (`warehouse.exec: `,
/// `ctx.storage.put: `). An engine's own text reaches the classifier
/// behind the host's wrapper (`warehouse exec failed: …`, `exec failed: …`,
/// `write failed: …`) or its driver's (`db error: ERROR: …`, `Code: 27.
/// DB::Exception: …`), so a column or setting an engine quotes with backticks
/// — MySQL, BigQuery, a JSON API body — sits past the head and stays
/// platform-side. As bare substrings these two markers let such a message
/// read as the app's own argument error, which never counts toward paging.
/// The first `: ` ends the prefix, so a prefix that itself carried one would
/// not match; none does, and a new one must not. A typed label is not a
/// prefix here: a label on the allowlist has already decided
/// ([`has_caller_error_label`]), and one off it must not become a way in.
fn is_argument_refusal(m: &str) -> bool {
    let head = match m.split_once(": ") {
        Some((prefix, rest)) if is_dotted_op(prefix) => rest,
        _ => m,
    };
    let Some(after_open) = head.strip_prefix('`') else {
        return false;
    };
    let Some((field, rest)) = after_open.split_once('`') else {
        return false;
    };
    identifier_like(field) && (rest.starts_with(" is required") || rest.starts_with(" must be"))
}

/// An op name the host prefixes its own refusals with (`warehouse.exec`,
/// `ctx.storage.put`). Dotted, so a driver's `ERROR: ` or ClickHouse's
/// `Code: ` does not read as one.
fn is_dotted_op(op: &str) -> bool {
    op.contains('.')
        && op
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
}

/// The typed labels the host's own code puts at the head of a refusal of the
/// call's arguments. A message opening with one is the app's own error,
/// whatever follows the label ([`has_caller_error_label`]): each is composed
/// by the host before anything is sent, from the payload alone, and fails the
/// same way on every call with that payload. An explicit list, never "any
/// CamelCase token": the host writes labels for the platform's conditions
/// too ([`PLATFORM_ERROR_LABELS`]), and a bare `ERROR: ` or `Code: ` head is
/// an engine's or a driver's, not a label at all.
///
/// - `InvalidEmailPayload` — a field of the app's email missing or malformed
///   (`emails/app_emailer.rs`, `emails/mime.rs`, and `host.rs` around serde's
///   own text).
/// - `TooManyRecipients`, `TooManyAttachments`, `AttachmentTooLarge` — the
///   app's payload over a per-send limit that is fixed and documented
///   (`MAX_RECIPIENTS_PER_SEND`, …): the count or size the app sent, refused
///   before SES is reached.
///
/// Every label the host writes is placed on this list or the other, with its
/// reason, and the unit test `every_typed_label_the_host_writes_is_placed`
/// reads the labels from the source, fails on one that is on neither, and
/// proves each placement against the classifier — so a new label must be
/// decided, not merely noticed.
const CALLER_ERROR_LABELS: &[&str] = &[
    "InvalidEmailPayload",
    "TooManyRecipients",
    "TooManyAttachments",
    "AttachmentTooLarge",
    // The app's own `ctx.email.send` loop against `MAX_EMAILS_PER_INVOCATION`, a
    // cap it can count. Split out of `RateLimitExceeded`, which stays the
    // emailer's label for SES throttling — a limit the app cannot see.
    "TooManyEmails",
    // A header the app handed `ctx.fetch` that is not a header. Validated where it
    // is added (`host.rs`), because leaving it to `send()` produced reqwest's
    // opaque `builder error`: it named nothing, and it paged.
    "InvalidFetchHeader",
    // `ctx.notify`'s payload malformed or over a documented limit
    // (`notifications/input.rs`) — a title too long, a link that leaves the
    // app, a target that is not one.
    "InvalidNotifyPayload",
    // The app's own `ctx.notify` loop against `MAX_NOTIFY_PER_INVOCATION`.
    "TooManyNotifications",
    // A kind the call sends that its manifest entry does not declare. Its own
    // mistake, and the message names the line to add.
    "NotifyKindUndeclared",
    // A kind in the `oxy.` namespace the platform keeps for its own notices
    // (`notifications/input.rs`). Publish refuses a manifest declaring one, so
    // a live hit is an app published before the rule, and still its own fix.
    "NotifyKindReserved",
    // `ctx.platform.facts({ weeks })` with a `weeks` that is not a number
    // (`host/platform_facts/serve.rs`): refused from the payload alone, before
    // any read, the same way on every call.
    "PlatformFactsBadRequest",
    // `ctx.events.publish` refused for its own arguments (`host/events_op.rs`):
    // a name the function does not publish or the build does not declare, a
    // key, a delay or a payload out of bounds, a payload holding U+0000 (which
    // Postgres cannot store), data its schema refuses, or a chain past its
    // depth. Each names what to change, before anything is written.
    "EventNotPublishable",
    "EventNotDeclared",
    "EventKeyInvalid",
    "EventDelayInvalid",
    "EventTooLarge",
    "EventPayloadInvalid",
    "EventSchemaMismatch",
    "EventDepthExceeded",
    // `ctx.oltp` SQL naming the platform's `oxy_events` schema
    // (`host/oltp_guard.rs`): the app's own statement, refused before it is sent.
    "OltpPlatformSchema",
    // App events are not on for the app's org (the `app_events` flag, off by
    // default): the reply tells the function, and a switch that is off on
    // purpose pages nobody. Refused before anything is written.
    "EventsNotEnabled",
    // `ctx.apps.call` / `ctx.apps.send` (`host/apps_op.rs`): each says what to
    // change, or is the callee's own failure, which the callee's invocation
    // reports on its own account. A busy pool is the shed counter's to report.
    "AppCallRefused",
    "AppCallNotFound",
    "AppCallNotCallable",
    "AppCallNotDeployed",
    "AppCallTimeout",
    "AppCallFailed",
    "AppCallBusy",
    "AppCallDepthExceeded",
    "AppCallCycle",
    // `ctx.tables.changes` from a run no table change started, or for another
    // event than the one that did (`host/table_ops.rs`): the function's own
    // call, the same on every attempt.
    "TableChangesNotYours",
    // A write to the table that woke the writer (`table_watch/loop_guard.rs`):
    // the function's own statement, refused before it is sent, the same on
    // every attempt.
    "EventLoop",
    // A platform action no org admin has approved for the app (or whose
    // approval its account no longer stands behind): the org's decision,
    // which the app can only report. `host/app_access_op.rs`.
    "AppAccessNotApproved",
    // A platform action refused for its own arguments: a bad name or id, a
    // location not in the org, a report the source would not load. The
    // platform's words, before anything changes.
    "AppActionInvalid",
    // A kiosk id that names nothing in the org.
    "AppActionNotFound",
];

/// The typed labels the host writes for a condition that is not the app's
/// arguments: each pages, as the platform's or the deployment's fault, or is
/// the app's usage rather than its payload. Read by the placement test
/// only; the classifier needs no list of what it does not accept.
///
/// - `SenderRejected` — an unverified SES identity: the deployment's
///   misconfiguration, not the app's condition. It says `` the `from` must be
///   a verified SES identity ``, and as a bare substring that marker once
///   read it as the app's own error.
/// - `EmailSendFailed`, `EmailNotConfigured` — SES or the emailer failing,
///   or the platform sender unset.
/// - `RateLimitExceeded`, `DailyLimitExceeded` — SES throttling and the
///   account's daily quota (`classify_ses_error`): the platform's sending
///   capacity, which the app cannot see or count, so both page. These used to
///   be shared with the host's per-invocation cap, which forced one placement
///   on two conditions and paged an app for its own loop; that half now writes
///   `TooManyEmails` and sits on the caller list.
/// - `AirhouseCapabilityMissing`, `EmailCapabilityMissing`,
///   `OltpCapabilityMissing`, `OrgCapabilityMissing`,
///   `StorageCapabilityMissing` — a capability the manifest lacks. `oxyc`
///   refuses to publish a function that calls one, so a live hit is a
///   platform surprise; the word `capability` classifies these
///   `not_allowed` before any marker is consulted. `PlatformCapabilityMissing`
///   is the same gate for `ctx.platform.facts`.
/// - `PlatformFactsNotEnabled` — the app's org is not one of the deployment's
///   internal orgs (`OXY_INTERNAL_ORGS`): the deployment's configuration, which
///   the app cannot change and an operator can. `not allowed` in its text
///   classifies it `not_allowed`.
/// - `PlatformFactsUnavailable` — the facts build failed (the database), with
///   the detail logged rather than handed to the app.
#[cfg(test)]
const PLATFORM_ERROR_LABELS: &[&str] = &[
    "SenderRejected",
    "EmailSendFailed",
    "EmailNotConfigured",
    "RateLimitExceeded",
    "DailyLimitExceeded",
    "AirhouseCapabilityMissing",
    "EmailCapabilityMissing",
    "EventsCapabilityMissing",
    "AppsCapabilityMissing",
    "OltpCapabilityMissing",
    "OrgCapabilityMissing",
    "PlatformCapabilityMissing",
    "PlatformFactsNotEnabled",
    "PlatformFactsUnavailable",
    "StorageCapabilityMissing",
    // `ctx.tables.changes` for a snapshot Airhouse has expired, a table that is
    // gone or an Airhouse that cannot be read (`host/table_ops.rs`): the
    // platform's data or its store, not the handler's arguments. It pages.
    "TableChangesUnavailable",
    // A capability the manifest lacks, as for the others above.
    "NotifyCapabilityMissing",
    // The org has no OLTP store to keep notification content in: an operator
    // provisions one. Pages, because nothing the app does fixes it.
    "NotifyStoreMissing",
    // The org's store or Oxy's bookkeeping failing mid-send.
    "NotifyFailed",
    // A capability the manifest lacks, as for the others above.
    "OxygenCapabilityMissing",
    // The platform failing to do an approved action, or a process with no
    // platform actions installed (`oxy_app_core::app_platform_seam`): ours.
    "AppActionUnavailable",
    "AppAccessUnavailable",
];

/// `label` is the lowercased head of the message, up to its first `: `.
fn is_caller_error_label(label: &str) -> bool {
    CALLER_ERROR_LABELS
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(label))
}

/// Whether a [`classify_host_error`] kind pages even when the handler catches
/// it. Not every counted kind is the platform failing. Some are the app's or
/// its config's own condition:
/// - `permission_denied` from a scheduled or manual airhouse write, which
///   holds only a Reader credential;
/// - `not_allowed` from a host missing in `allow_hosts`;
/// - `timeout` from a third party slow to answer `ctx.fetch`.
///
/// Those pages are accepted noise. The new-in-a-week rule and the
/// per-function and hourly caps in `failure_alert` bound them.
/// `not_found` is ordinary control flow (a `storage.head` probe for an object
/// not written yet), `bad_request` is the app's own argument error
/// ([`is_caller_error`]), and `cancelled` is someone asking the run to stop.
///
/// `quota_exceeded` and `unreachable` count: they were `host_call_failed`
/// until they had names, and a name must not take a page away.
pub(super) fn counts_toward_paging(kind: &str) -> bool {
    matches!(
        kind,
        "host_call_failed"
            | "timeout"
            | "permission_denied"
            | "not_allowed"
            | "quota_exceeded"
            | "unreachable"
    )
}

/// Every fixed name a host op pages under: the `name` column of the host-op
/// registry (`env_policy::HostOp`), in registry order, and so the one list
/// `runtime::host_call_span` names an op from — a family's sub-op resolved
/// by `HostOp::of`, one off the list paged as `<family>.other`
/// (`Family::other_name`), never as the string the isolate sent. A new op
/// cannot be named without a row.
///
/// This is the list `tests/custom_apps/canary_coverage.rs` reads: every name
/// on it is exercised by a step of the platform canary
/// (`customer-apps/examples/platform-canary`) or exempted there with a reason.
/// A name added here without either fails that test.
pub const HOST_OPS: &[&str] = super::env_policy::HostOp::NAMES;

/// Row count and truncation flag from a `ctx.query` reply, when the reply
/// has the `{ rows: [...], truncated: bool }` shape.
pub(super) fn rows_and_truncated(value: &serde_json::Value) -> (Option<u64>, Option<bool>) {
    let rows = value
        .get("rows")
        .and_then(|r| r.as_array())
        .map(|r| r.len() as u64);
    let truncated = value.get("truncated").and_then(|t| t.as_bool());
    (rows, truncated)
}

/// The upstream status from a `ctx.fetch` reply.
pub(super) fn fetch_status(value: &serde_json::Value) -> Option<u64> {
    value.get("status").and_then(|s| s.as_u64())
}

/// The FaaS semconv trigger for an invocation `mode`.
pub(super) fn faas_trigger(mode: &str) -> &'static str {
    match mode {
        "route" => "http",
        "schedule" => "timer",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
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
            // The emailer moved down to `oxy-app-core`; the host and its ops came here.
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
            // then to `oxy-notifications` (domain S2).
            "../notifications/src",
            // The loop guard's refusal is written beside the guard.
            "src/events/app_events/table_watch/loop_guard.rs",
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
        use super::super::env_policy::HostOp;
        let names: Vec<&str> = HostOp::ALL.iter().map(|op| op.name()).collect();
        assert_eq!(names, HOST_OPS);
    }

    /// A held or refused call is the policy working, not a failure: it pages
    /// nobody and leaves no host-call failure on the invocation — where the
    /// policy decides. In production the labels mean nothing.
    #[test]
    fn a_held_or_refused_call_never_pages_where_the_policy_decides() {
        use super::super::env_policy::{HostOp, held_message, refused_message};
        use oxy_app_core::custom_app_environment::AppEnvironment;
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
}

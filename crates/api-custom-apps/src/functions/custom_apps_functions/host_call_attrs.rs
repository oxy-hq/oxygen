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

pub(super) use oxy_shared::sql_literal::identifier_like;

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
    use oxy_custom_apps_runtime::env_policy::{HELD_LABEL, REFUSED_LABEL};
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
    // `ctx.math`'s options or candidates refused, from the payload against the
    // decision's spec, before anything is queued (`host/math_op.rs`).
    "DecisionBadRequest",
    // The app named a decision that is not there or is another app's, or a
    // run it does not own: its own mistake, the same answer on every call.
    "DecisionNotFound",
    // The workspace's in-flight cap on decision runs, a limit the message
    // states with its numbers: the app's own usage, like `TooManyEmails`.
    "DecisionTooManyRuns",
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
    "DecisionsCapabilityMissing",
    // The workspace has no compiled revision yet: the platform's compile, not
    // the app. Retryable, and it pages if it persists unhandled.
    "DecisionRetryable",
    // Starting or reading a run failed on the platform's side; the cause is
    // logged, never handed to the app.
    "DecisionUnavailable",
    "OxygenCapabilityMissing",
    // The platform failing to do an approved action, or a process with no
    // platform actions installed (`oxy_surface_core::app_platform_seam`): ours.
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
pub const HOST_OPS: &[&str] = oxy_custom_apps_runtime::env_policy::HostOp::NAMES;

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
#[path = "host_call_attrs_tests.rs"]
mod tests;

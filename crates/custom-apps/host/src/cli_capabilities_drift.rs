//! Guards on the gate list in `host.rs`: `FunctionCapabilities`' fields against
//! the host-op registry, and the text scans the other drift guards share.
//!
//! What it checks: every field of `FunctionCapabilities` is either a gate some
//! registry row reads or listed in [`NOT_GATES`], and the reverse. A
//! `Capability` naming a field the struct lacks, or a gate no op answers to,
//! fails here, so the registry cannot disagree with the struct.
//!
//! What it no longer checks: the gate -> ops map and the other host facts
//! `oxyc` and `@oxy-hq/sdk/testing` copy. Those are generated from the host's
//! own values by `host_contract_gen.rs`, which fails when the committed
//! TypeScript is stale.
//!
//! Text scans, so it needs no database, and `include_str!` makes a rename of `host.rs` a compile error
//! rather than a test that quietly scans nothing.

use std::collections::BTreeSet;

const HOST_RS: &str = include_str!("host.rs");

/// Fields of `FunctionCapabilities` that are NOT gates: a retention policy, a
/// byte ceiling, the writer an event publish is written as, the build's
/// declared events (an app-level block, not a function's capability), the
/// pipelines an upload may name (its gate is `source_uploads`) and whether the
/// build declares tables under `oltpChanges` (a production `ctx.oltp`
/// transaction is then signed) shape a call that is allowed rather than gate a
/// capability. `catalog_install` is not a gate a manifest opens: it marks a
/// catalog install's run, which the host refuses `ctx.airway.run` for, and
/// `read_only` is a promise the function makes: it closes every side effect
/// rather than opening a gate. `device_org_read` is no manifest key either: it
/// narrows the `org_read` gate for a frontline device's run, set from the
/// caller by `for_the_caller`. The TypeScript file carries the same names in its own doc
/// comment, and another non-gate field has to be added here on purpose — the
/// test below fails until it is, which is the point.
pub(super) const NOT_GATES: &[&str] = &[
    "storage_retention",
    "fetch_max_bytes",
    "events_writer",
    "event_catalog",
    "source_upload_pipelines",
    "oltp_changes",
    "catalog_install",
    "read_only",
    "device_org_read",
];

/// Strip full-line `//` comments and `/* … */` blocks, trimming what is left.
/// The same conservative, line-oriented shape as `custom_apps_client.rs`: a
/// trailing comment on a line of code is left alone, because deciding where it
/// starts needs a tokenizer, and nothing scanned here puts a field behind one.
pub(super) fn strip_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut in_block = false;
    for line in src.lines() {
        let trimmed = line.trim();
        if in_block {
            if let Some((_, rest)) = trimmed.split_once("*/") {
                in_block = false;
                if !rest.trim().is_empty() {
                    out.push_str(rest.trim());
                    out.push('\n');
                }
            }
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if trimmed.starts_with("/*") {
            if !trimmed.contains("*/") {
                in_block = true;
            }
            continue;
        }
        out.push_str(trimmed);
        out.push('\n');
    }
    out
}

/// Every `"quoted"` string on a line, in order.
pub(super) fn quoted(line: &str) -> Vec<String> {
    line.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

/// The `pub <name>:` fields of `pub struct FunctionCapabilities`, in order.
pub(super) fn host_capability_fields(host: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut in_struct = false;
    for line in host.lines() {
        if line.starts_with("pub struct FunctionCapabilities {") {
            in_struct = true;
            continue;
        }
        if !in_struct {
            continue;
        }
        if line == "}" {
            break;
        }
        if let Some(rest) = line.strip_prefix("pub ") {
            if let Some((name, _)) = rest.split_once(':') {
                fields.push(name.trim().to_string());
            }
        }
    }
    fields
}

/// The registry's gate fields are the struct's gate fields: a `Capability`
/// naming a field the struct lacks, or a struct gate no row reads, fails.
#[test]
fn the_registry_gates_are_the_struct_fields() {
    use oxy_custom_apps_runtime::env_policy::{Capability, HostOp};
    let host = strip_comments(HOST_RS);
    let gates: BTreeSet<String> = host_capability_fields(&host)
        .into_iter()
        .filter(|f| !NOT_GATES.contains(&f.as_str()))
        .collect();
    let registry: BTreeSet<String> = HostOp::ALL
        .iter()
        .filter_map(|op| op.spec().capability.host_field())
        .map(str::to_string)
        .collect();
    assert_eq!(
        registry, gates,
        "registry capabilities vs `FunctionCapabilities` gates"
    );
    // `storage.copy` answers to both storage fields and names neither.
    assert_eq!(Capability::StorageReadAndWrite.host_field(), None);
    assert!(HostOp::gated_by("storage_read").contains(&"storage.copy"));
    assert!(HostOp::gated_by("storage_write").contains(&"storage.copy"));
}

#[test]
fn the_scan_ignores_commented_out_fields() {
    let host = strip_comments(
        r#"
        /// pub not_a_field: bool,
        pub struct FunctionCapabilities {
            /// A gate.
            pub secrets_write: bool,
            pub oltp: WriterCapability,
        }
        pub struct Other {
            pub unrelated: bool,
        }
        "#,
    );
    assert_eq!(host_capability_fields(&host), vec!["secrets_write", "oltp"]);
}

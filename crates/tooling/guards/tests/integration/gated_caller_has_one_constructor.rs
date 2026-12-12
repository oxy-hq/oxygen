//! The gate's admitted caller (`oxy_host_dispatch::gate_response::GatedCaller`) is
//! built in exactly one place: `oxy_custom_apps::gate::CustomAppContext::gated`.
//!
//! Its `staging_pin` picks the custom-app result-cache partition
//! (`oxy_shared::pin_scope::scope_for`): `""` on live, `staging-pin:<uuid>` on a
//! pinned staging request. A second constructor that took the pin from
//! anywhere but the gate's own context would serve a branch's answer to live
//! users, and nothing would fail to compile. So the type's fields are private,
//! its one constructor is `GatedCaller::from_gate`, and this guard holds the
//! rest:
//!
//! - `from_gate` is called only from `crates/custom-apps/core/src/core/gate.rs`;
//! - every place that runs the gate and opens the semantic boundary
//!   (`oxy-api-custom-apps-agent`'s `custom_apps_gates`, and, for
//!   `oxy-api-world-model`, `oxy-server`'s adapter of its
//!   `CustomAppBoundaries` port) passes the context's `gated()`, so each gets
//!   its `staging_pin` from that constructor. (`oxy-api-custom-apps`' own `AppState` copy of the wrapper,
//!   dead in `src`, was deleted in domain S1-6c.)
//!
//! And the boundary opens only after a gate: `open_semantic_boundary` runs no
//! gate itself, so its production callers are exactly `oxy-server`'s adapters
//! of the surfaces' boundary ports ([`the_semantic_boundary_opens_only_behind_a_gate`]):
//!
//! - `oxy-api-custom-apps-agent`'s (since S3-7 CA-d2) opens for the caller its
//!   port hands it, and the port's one production caller is the surface's
//!   wrapper, which runs `check_custom_app_gates` first;
//! - `oxy-api-world-model`'s (since domain S3-3d) runs the gate itself, since
//!   the custom-apps contracts wave (2026-12-10) moved the gate behind the
//!   port: its `enter` runs `check_custom_app_gates` before it opens the
//!   boundary with the answer. A hand-built
//! `CustomAppContext` can't stand in for a gate that ran: its private
//! `_gate_ran` field means only the gate module builds one.
//!
//! Depth stage C (A2, 2026-11-27) moved the gate up into the surfaces; this is
//! what keeps its answer from being rebuilt by hand in each of them, and the
//! boundary from being opened without it.

use std::path::{Path, PathBuf};

const CONSTRUCTOR_CALL: &str = "GatedCaller::from_gate(";
/// The one file allowed to call [`CONSTRUCTOR_CALL`].
const THE_ONE_CALLER: &str = "@ca/core/gate.rs";
/// The places that run the gate and then open the semantic boundary, each
/// with the function that does both and the call that hands on the gate's
/// answer: `(file, wrapper, call)`.
const SURFACES: &[(&str, &str, &str)] = &[
    // The agent piece's wrapper (domain CA3), which the data plane's
    // metric-tree twins enter by; through its `AgentWorkspaces` port since
    // domain S3-7 CA-d2.
    (
        "@ca/custom_apps_gates.rs",
        "fn enter_semantic_boundary(",
        "workspaces.open_boundary(app.gated())",
    ),
    // `oxy-api-world-model`'s twins enter through their `CustomAppBoundaries`
    // port, whose oxy-server adapter runs the gate itself (2026-12-10).
    (
        "../server/src/surface_contexts/world_model.rs",
        "async fn enter(",
        "open_semantic_boundary(app.gated(), &self.host)",
    ),
];
/// The port adapters that run the gate themselves (a [`SURFACES`] entry), so
/// they open the boundary for the gate's own answer, not for a handed caller.
const GATED_ADAPTERS: &[&str] = &["../server/src/surface_contexts/world_model.rs"];
/// Each surface's port: a call of its opening method anywhere, the port's one
/// adapter, the adapter's method, and the call by which that method opens the
/// boundary for the caller the port was handed (its argument), nothing else.
struct PortAdapter {
    surface: &'static str,
    open_call: &'static str,
    adapter: &'static str,
    method: &'static str,
    opens_with: &'static str,
}
const PORT_ADAPTERS: &[PortAdapter] = &[PortAdapter {
    surface: "@ca/custom_apps_gates.rs",
    open_call: ".open_boundary(",
    adapter: "../server/src/surface_contexts/custom_apps_agent.rs",
    method: "async fn open_boundary(",
    opens_with: "open_semantic_boundary(caller, &self.host)",
}];
const BOUNDARY_CALL: &str = "open_semantic_boundary(";
/// What each surface wrapper runs before it hands its port the gate's answer.
const GATE_CALL: &str = "check_custom_app_gates(";

/// Whether `path` is test code: an integration-test directory or a
/// `*_tests.rs` file a module pulls in with `#[path]`.
fn is_test_file(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str() == "tests")
        || path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().ends_with("_tests.rs"))
}

/// The calls of `needle` (ending in `(`) in `text`'s non-comment lines,
/// leaving out its definition (`fn name(`) and inline `#[cfg(test)] mod`
/// blocks.
fn production_calls(text: &str, needle: &str) -> usize {
    let mut count = 0;
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if line == "#[cfg(test)]"
            && lines
                .peek()
                .is_some_and(|next| next.starts_with("mod ") && next.ends_with('{'))
        {
            for inner in lines.by_ref() {
                if inner == "}" {
                    break;
                }
            }
            continue;
        }
        if line.trim_start().starts_with("//") {
            continue;
        }
        count += line
            .match_indices(needle)
            .filter(|(at, _)| !line[..*at].ends_with("fn "))
            .count();
    }
    count
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if name == "target" || name.starts_with('.') {
                continue;
            }
            rust_files(&path, out);
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

/// `path` as `../<crate>/…`, and a file in a custom-apps crate as `@ca/<path in its src>`
/// (`custom_apps.rs`, the one list of those crates), the form the pins are written in.
fn relative(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root.join("..")).unwrap_or(path);
    crate::custom_apps::neutral(&format!("../{}", rel.display()))
}

/// The file a pin names: a neutral custom-apps pin resolves through the crate list
/// (panicking when it names none or several), any other is relative to `crates/tooling/guards`.
fn locate(root: &Path, pin: &str) -> PathBuf {
    if pin.starts_with(crate::custom_apps::NEUTRAL) {
        crate::custom_apps::resolve(pin)
    } else {
        root.join(pin)
    }
}

/// The non-test files under `crates/` (this crate left out) whose production
/// code calls `needle`, relative to `root`, sorted.
fn production_callers(root: &Path, needle: &str) -> Vec<String> {
    let mut files = Vec::new();
    rust_files(&root.join(".."), &mut files);
    let guards = crate::guards_dir()
        .canonicalize()
        .expect("crates/tooling/guards");
    let mut callers: Vec<String> = files
        .iter()
        .filter(|path| !is_test_file(path))
        .filter(|path| {
            !path
                .canonicalize()
                .map(|p| p.starts_with(&guards))
                .unwrap_or(false)
        })
        .filter(|path| {
            std::fs::read_to_string(path)
                .map(|text| production_calls(&text, needle) > 0)
                .unwrap_or(false)
        })
        .map(|path| relative(root, path))
        .collect();
    callers.sort();
    callers
}

#[test]
fn gated_caller_has_one_constructor() {
    let root = crate::guards_root();
    let mut files = Vec::new();
    rust_files(&root.join(".."), &mut files);
    assert!(
        files.len() > 100,
        "walked only {} files under {}: the scan would pass by finding nothing",
        files.len(),
        root.join("..").display()
    );
    let guards = crate::guards_dir()
        .canonicalize()
        .expect("crates/tooling/guards");
    let mut callers: Vec<String> = files
        .iter()
        .filter(|path| {
            !path
                .canonicalize()
                .map(|p| p.starts_with(&guards))
                .unwrap_or(false)
        })
        .filter(|path| {
            std::fs::read_to_string(path)
                .map(|text| text.contains(CONSTRUCTOR_CALL))
                .unwrap_or(false)
        })
        .map(|path| relative(&root, path))
        .collect();
    callers.sort();
    // The one caller exists, in exactly one custom-apps crate.
    crate::custom_apps::resolve(THE_ONE_CALLER);
    assert_eq!(
        callers,
        vec![THE_ONE_CALLER.to_string()],
        "`{CONSTRUCTOR_CALL}` must have one caller, `CustomAppContext::gated`: \
         its `staging_pin` picks the live/staging result-cache partition, so \
         a second constructor can serve a branch's answer to live users. Call \
         `ctx.gated()` instead."
    );
}

#[test]
fn both_surfaces_take_the_gates_answer_from_gated() {
    let root = crate::guards_root();
    for (surface, _, call) in SURFACES {
        let path = locate(&root, surface);
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        assert!(
            text.contains(call),
            "{surface} should open the semantic boundary with `{call}`, \
             so its caller and staging pin come from the one constructor"
        );
        assert!(
            !text.contains("GatedCaller {"),
            "{surface} builds a `GatedCaller` by hand; take `app.gated()`"
        );
    }
}

/// `open_semantic_boundary` runs no gate: the surface must have run it. So
/// its production callers are exactly the surface wrappers in
/// [`SURFACES`], and in each the gate call comes before the boundary call. A
/// new caller anywhere else could open the boundary for a caller and a pin
/// no gate admitted.
#[test]
fn the_semantic_boundary_opens_only_behind_a_gate() {
    let root = crate::guards_root();
    let mut expected: Vec<String> = PORT_ADAPTERS
        .iter()
        .map(|port| port.adapter.to_string())
        .chain(GATED_ADAPTERS.iter().map(|adapter| adapter.to_string()))
        .collect();
    expected.sort();
    assert_eq!(
        production_callers(&root, BOUNDARY_CALL),
        expected,
        "`open_semantic_boundary` runs no gate, so only the surfaces' port adapters, \
         which open for the caller their port hands them, may call it. Enter through \
         the surface's `enter_semantic_boundary` instead."
    );
    for port in PORT_ADAPTERS {
        // The port opens the boundary only for the caller it was handed...
        let adapter =
            std::fs::read_to_string(root.join(port.adapter)).expect("port adapter source");
        let open = adapter
            .find(port.method)
            .unwrap_or_else(|| panic!("{} should define `{}`", port.adapter, port.method));
        assert!(
            adapter[open..].contains(port.opens_with),
            "{}: `{}` must open the boundary with `{}`",
            port.adapter,
            port.method,
            port.opens_with
        );
        // ...and only its surface's wrapper hands it one.
        assert_eq!(
            production_callers(&root, port.open_call),
            vec![port.surface.to_string()],
            "`{}` opens a boundary with no gate of its own, so only the surface \
             wrapper that runs `check_custom_app_gates` first may call it",
            port.open_call
        );
    }
    for (surface, wrapper_fn, call) in SURFACES {
        let text = std::fs::read_to_string(locate(&root, surface)).expect("surface source");
        let wrapper = text
            .find(wrapper_fn)
            .unwrap_or_else(|| panic!("{surface} should define `{wrapper_fn}`"));
        let boundary = wrapper
            + text[wrapper..]
                .find(call)
                .unwrap_or_else(|| panic!("{surface}'s wrapper should call `{call}`"));
        assert!(
            text[wrapper..boundary].contains(GATE_CALL),
            "{surface}: `{wrapper_fn}` must run `{GATE_CALL}` before `{call}`"
        );
    }
}

/// The derivation above, on fixtures: a call counts, its definition, a
/// comment and an inline test module do not.
#[test]
fn a_boundary_call_is_a_call_not_a_mention() {
    let source = [
        "pub async fn open_semantic_boundary(caller: GatedCaller<'_>) {}",
        "// open_semantic_boundary(app.gated()) in a comment",
        "fn enter() { open_semantic_boundary(app.gated()).await; }",
        "#[cfg(test)]",
        "mod tests {",
        "    fn t() { open_semantic_boundary(x); }",
        "}",
    ]
    .join("\n");
    assert_eq!(production_calls(&source, BOUNDARY_CALL), 1);
}

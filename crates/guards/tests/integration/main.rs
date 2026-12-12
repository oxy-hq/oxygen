//! Workspace-wide guards: source and manifest scans across every crate.
//!
//! One binary for the whole crate; add a case as a `mod` here, never as a new
//! `tests/*.rs`. These moved out of `oxy-app`'s `authz`, `platform` and
//! `routing` groups in decompose GRD (2026-11-24). They read source text, so they
//! never needed oxy-app's dependency graph: this link carries no DuckDB,
//! DataFusion, Arrow or AWS SDK, and rebuilds only when a file here changes.
//! `oxy-guards` depends on nothing it scans, so graph-based test selection
//! never picks it; `.config/test-selection.toml` runs it on every PR
//! (`always-test`).
//!
//! **Ungrouped in `.config/nextest.toml`, deliberately.** Nothing here opens a
//! database, so the binary runs at full parallelism. `shared_db_registry` scans
//! this directory too and fails the build the day a case here starts reaching
//! the shared `OXY_DATABASE_URL`.
//!
//! Paths: `CARGO_MANIFEST_DIR` is `crates/guards`, so `..` is still `crates/`
//! and `../..` the repo root, exactly as from `crates/app`. The scanners that
//! walked oxy-app's own `src` (and key their rows `../<crate>/src/…`) take
//! [`guards_root`]. Their oxy-app self-roots went with the crate in decompose
//! DEL (2026-11-25); none of them walks this crate's empty `src`, which would
//! pass by finding nothing.

use std::path::PathBuf;

mod airhouse_ddl_declares_no_keys;
mod app_scope_boundary;
mod authz_boundaries;
mod caller_has_pinned_constructors;
mod compiled_reader_is_not_a_back_door;
mod config_write_routes;
mod custom_apps;
mod document_write_guards;
mod env_reads;
mod gated_caller_has_one_constructor;
mod handler_spawns;
mod ide_router_state_impls;
mod no_dropped_partner_tables;
mod paginated_links_keep_the_api_prefix;
mod project_context_impls;
mod sentry_hub_scan;
mod shared_db_registry;
mod sink_filters_keep_the_sentry_report_out;
mod source;
mod surface_contract;
mod undeclared_mounts_stay_diskless;
mod users_attach_with_their_principal;
mod warehouse_statements_reach_the_engine_undecorated;
mod workspace_path_backdoor;
mod workspace_path_escape_hatch;
mod workspace_path_needs_is_dir;

/// `crates/guards`, the anchor the scanners key their walks and rows from:
/// every row reads `../<crate>/src/…`, as it did from `crates/app` before
/// decompose DEL deleted that crate (2026-11-25).
///
/// Never join `src` onto this: `crates/guards/src` is an empty `lib.rs`, and a
/// walk rooted there passes by scanning nothing. Fails closed if the anchor
/// stops being a sibling of the crates the scanners walk.
fn guards_root() -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    assert!(
        root.join("../server/src").is_dir() && root.join("../infrastructure/app-core/src").is_dir(),
        "{} is no longer beside crates/server and crates/infrastructure/app-core: the scanners \
         rooted on it would pass by walking nothing. Repoint them.",
        root.display()
    );
    root
}

/// How many HTTP surface crates (`oxy-api-*`) the workspace holds today. A floor,
/// not a target: it only moves down when a surface is deleted on purpose.
const SURFACE_CRATE_FLOOR: usize = 29;

/// A surface crate: its `[package] name` and the directory holding its `Cargo.toml`.
struct Surface {
    package: String,
    dir: PathBuf,
}

/// The `[package] name` of a `Cargo.toml`'s text, by a line scan.
fn package_name(manifest: &str) -> Option<String> {
    let mut in_package = false;
    for line in manifest.lines() {
        let code = line.split('#').next().unwrap_or_default().trim();
        if code.starts_with('[') {
            in_package = code == "[package]";
        } else if in_package
            && let Some((key, value)) = code.split_once('=')
            && key.trim() == "name"
        {
            return Some(value.trim().trim_matches('"').to_string());
        }
    }
    None
}

/// The surface crates that live under `crates/agentic/` (phase D wave 3b moved
/// `oxy-api-airway`, `oxy-api-eval` and `oxy-api-automations` there), as
/// `agentic/<dir>/` paths relative to `crates/`. The walks over the agentic
/// crates skip them: they are HTTP surfaces, which those walks never read, and
/// the move kept every guard's scope as it was.
fn agentic_surface_dirs() -> Vec<String> {
    let crates = guards_root()
        .parent()
        .expect("crates/guards has a parent")
        .to_path_buf();
    surface_crates()
        .into_iter()
        .filter_map(|s| {
            let rel = s
                .dir
                .strip_prefix(&crates)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            rel.starts_with("agentic/").then(|| format!("{rel}/"))
        })
        .collect()
}

fn collect_surfaces(dir: &std::path::Path, out: &mut Vec<Surface>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if !path.is_dir() || name.starts_with('.') {
            continue;
        }
        if matches!(name.as_str(), "src" | "tests" | "target" | "node_modules") {
            continue;
        }
        if let Ok(manifest) = std::fs::read_to_string(path.join("Cargo.toml"))
            && let Some(package) = package_name(&manifest)
            && package.starts_with("oxy-api-")
        {
            out.push(Surface {
                package,
                dir: path.clone(),
            });
        }
        collect_surfaces(&path, out);
    }
}

/// Every surface crate, found by `[package] name` (`oxy-api-*`) wherever it sits
/// under `crates/`, so a move into `crates/<domain>/api` does not hide it. Keyed
/// on the directory name it would find fewer crates and still pass. Fails when it
/// finds fewer than [`SURFACE_CRATE_FLOOR`].
fn surface_crates() -> Vec<Surface> {
    let mut out = Vec::new();
    // `crates/`, as `guards_root().parent()`, so the paths are prefixed the same way
    // as the scanners that walk from `CARGO_MANIFEST_DIR`'s parent.
    let crates = guards_root()
        .parent()
        .expect("crates/guards has a parent")
        .to_path_buf();
    collect_surfaces(&crates, &mut out);
    out.sort_by(|a, b| a.package.cmp(&b.package));
    assert!(
        out.len() >= SURFACE_CRATE_FLOOR,
        "found {} oxy-api-* surface crates under crates/, expected at least {SURFACE_CRATE_FLOOR}: \
         the scan is broken, and a guard that scans fewer crates passes by checking less",
        out.len()
    );
    out
}

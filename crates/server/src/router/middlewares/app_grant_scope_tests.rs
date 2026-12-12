use std::path::{Path, PathBuf};

/// The custom-apps crates, for the `@ca/` pins below (the one list, which the guards in
/// `oxy-guards` read too).
#[allow(dead_code)]
mod custom_apps_crates {
    include!("../../../../infrastructure/route-catalog/custom_apps_crates.rs");
}

fn rust_sources(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if name != "target" && name != "tests" && !name.starts_with('.') {
                rust_sources(&path, found);
            }
        } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") {
            found.push(path);
        }
    }
}

/// The four entry points that admit a sandbox agent token, and no other.
///
/// Every authenticator is built with `Admit` or `Refuse`, so a new entry point
/// has to choose; this is what makes choosing `Admit` a reviewed decision.
/// Each admitting site sits behind a fence: `api_auth_layers` mounts
/// `app_grant_scope_middleware`, and `/fn` runs after `serve_tree_refuses`
/// (`oxy_custom_apps::sandbox_reach`), as does the sandbox's page
/// (`serve/mod.rs`, the same fence, then `resolve::authorize` per
/// environment). `/logs` is checked by its handler.
#[test]
fn only_four_entry_points_admit_a_sandbox_agent_token() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/");
    let mut sources = Vec::new();
    rust_sources(crates, &mut sources);
    assert!(sources.len() > 500, "the walk lost the workspace");

    let mut admitting: Vec<String> = sources
        .iter()
        .filter(|path| {
            std::fs::read_to_string(path).is_ok_and(|text| {
                text.lines().any(|line| {
                    let code = line.split("//").next().unwrap_or("");
                    code.contains("SandboxAgent::Admit")
                })
            })
        })
        .map(|path| {
            // A custom-apps file is `@ca/<path in its crate's src>`, whichever
            // custom-apps crate holds it (the one list, `custom_apps_crates.rs`).
            custom_apps_crates::neutral_custom_apps_path(
                &path
                    .strip_prefix(crates)
                    .expect("under crates/")
                    .to_string_lossy()
                    .replace('\\', "/"),
            )
        })
        .collect();
    admitting.sort();
    assert_eq!(
        admitting,
        [
            // The `/fn` route's authentication (custom-apps split B5 moved it
            // out of `functions/custom_apps_functions/mod.rs`).
            "@ca/function_request.rs",
            // The operator log reads: the operate surface's since custom-apps
            // split C11b (`admin/logs.rs` in `oxy-api-custom-apps` before).
            "@ca/logs.rs",
            // The serve route itself: the serve surface's crate root since
            // custom-apps split C7 (a crate root keeps its crate).
            "custom-apps/api-serve/src/lib.rs",
            "server/src/router/protected.rs",
        ],
        "a new entry point admits a sandbox agent token: put it behind the route allow-list \
         (`app_grant_scope`), then list it here"
    );
}

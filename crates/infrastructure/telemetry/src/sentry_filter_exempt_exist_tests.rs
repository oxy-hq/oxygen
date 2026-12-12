//! Guard for the custom-apps Sentry exemptions: every `CUSTOM_APPS_MARKER_EXEMPT`
//! entry must still name a module in the source tree.
//!
//! The entries are module paths, so a crate split or a file move that leaves one
//! behind silently stops exempting it: the module's errors are dropped as
//! customer data (what happened to the webhook receiver before #5107). The
//! per-module `sentry_class_pin` tests catch a move of the module they sit in;
//! this one catches every entry at once, from here. The other direction (a new
//! custom-apps crate without the marker in its lib name, which would fail open)
//! is checked by `scripts/ci/crate_domains.py`.
//!
//! Beside `sentry_filter.rs` rather than inside it: that file is over its size
//! budget.

use std::fs;
use std::path::{Path, PathBuf};

use crate::sentry_filter::{CUSTOM_APPS_MARKER_EXEMPT, CUSTOM_APPS_MODULE_MARKER};

/// Entries that name a module through a `pub use` alias in their crate's
/// `lib.rs`, not by a file: (alias, the real path, which must also be listed).
/// `oxy_custom_apps::automation_run` is the pre-CA0 path, kept so its pins hold.
const ALIASES: [(&str, &str); 1] = [(
    "oxy_custom_apps::automation_run",
    "oxy_custom_apps::core::automation_run",
)];

/// `crates/`, under the nearest ancestor holding `Cargo.lock` (walked, not
/// counted in `..` hops, so a move of this crate cannot repoint it).
fn workspace_crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|p| p.join("Cargo.lock").is_file())
        .expect("a Cargo.lock above this crate")
        .join("crates")
}

/// The `src` directory of the workspace crate whose lib name is `lib_name`.
fn crate_src(lib_name: &str) -> Option<PathBuf> {
    let crates = workspace_crates_dir();
    let mut manifests = Vec::new();
    for depth_one in fs::read_dir(&crates).ok()?.flatten() {
        manifests.push(depth_one.path());
        if let Ok(inner) = fs::read_dir(depth_one.path()) {
            manifests.extend(inner.flatten().map(|e| e.path()));
        }
    }
    manifests.into_iter().find_map(|dir| {
        let manifest = fs::read_to_string(dir.join("Cargo.toml")).ok()?;
        let name = manifest
            .lines()
            .map(str::trim)
            .find_map(|line| line.strip_prefix("name = \""))?
            .split('"')
            .next()?
            .replace('-', "_");
        (name == lib_name).then(|| dir.join("src"))
    })
}

/// Whether `text` declares `mod <name>` (any visibility) as a whole identifier,
/// followed by `{` or `;`. Not a substring match: `mod app_function_env;` does
/// not declare `app_function`.
fn declares_mod(text: &str, name: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start();
        let line = match line.strip_prefix("pub") {
            Some(rest) => match rest.trim_start().strip_prefix('(') {
                Some(restricted) => restricted.split_once(')').map_or("", |(_, r)| r),
                None => rest,
            },
            None => line,
        };
        line.trim_start()
            .strip_prefix("mod")
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .and_then(|rest| rest.trim_start().strip_prefix(name))
            .is_some_and(|rest| matches!(rest.trim_start().chars().next(), Some('{' | ';')))
    })
}

/// Resolve `segments` exactly under `src`: each is a file `<seg>.rs`, a
/// `<seg>/mod.rs`, or an inline `mod <seg>` in the file above it.
fn resolve_in(src: &Path, segments: &[&str]) -> Result<(), String> {
    let mut dir = src.to_path_buf();
    let mut file: Option<PathBuf> = None;
    for segment in segments {
        let flat = dir.join(format!("{segment}.rs"));
        let nested = dir.join(segment).join("mod.rs");
        if flat.is_file() {
            file = Some(flat);
        } else if nested.is_file() {
            file = Some(nested);
        } else {
            let inline = file
                .as_ref()
                .and_then(|f| fs::read_to_string(f).ok())
                .is_some_and(|text| declares_mod(&text, segment));
            if !inline {
                return Err(format!("no module `{segment}` under {}", dir.display()));
            }
        }
        dir = dir.join(segment);
    }
    Ok(())
}

/// Whether `module` (`crate::a::b`) is a file or an inline `mod` under `src`.
fn module_exists(module: &str) -> Result<(), String> {
    let mut segments = module.split("::");
    let lib = segments.next().unwrap_or_default();
    let src = crate_src(lib).ok_or_else(|| format!("no workspace crate has lib name {lib}"))?;
    resolve_in(&src, &segments.collect::<Vec<_>>())
}

#[test]
fn every_exempt_entry_names_a_module_that_still_exists() {
    let mut stale = Vec::new();
    for entry in CUSTOM_APPS_MARKER_EXEMPT {
        let real = ALIASES
            .iter()
            .find(|(alias, _)| *alias == entry)
            .map(|(_, real)| *real);
        if let Some(real) = real {
            if !CUSTOM_APPS_MARKER_EXEMPT.contains(&real) {
                stale.push(format!("{entry}: its alias target {real} is not exempt"));
            }
            continue;
        }
        if let Err(why) = module_exists(entry) {
            stale.push(format!("{entry}: {why}"));
        }
    }
    assert!(
        stale.is_empty(),
        "CUSTOM_APPS_MARKER_EXEMPT names modules that moved or are gone, so their \
         errors are silently dropped as customer data; point each at its new path:\n  {}",
        stale.join("\n  ")
    );
}

#[test]
fn every_exempt_entry_sits_under_the_marker() {
    // An entry without the marker exempts nothing: the filter never drops it.
    for entry in CUSTOM_APPS_MARKER_EXEMPT {
        assert!(
            entry.contains(CUSTOM_APPS_MODULE_MARKER),
            "{entry} lacks the marker, so the exemption is dead weight: delete it"
        );
    }
}

#[test]
fn an_exempt_entry_that_moved_is_reported() {
    // The checker itself: a path that does not exist must fail, or the guard
    // above passes for the wrong reason.
    assert!(module_exists("oxy_api_custom_apps::admin::app_publish_tokens").is_ok());
    assert!(module_exists("oxy_api_custom_apps::admin::moved_away").is_err());
    assert!(module_exists("oxy_no_such_crate::x").is_err());
}

#[test]
fn a_sibling_sharing_a_prefix_does_not_satisfy_an_entry() {
    let root = std::env::temp_dir().join(format!("oxy-exempt-guard-{}", std::process::id()));
    let webhooks = root.join("webhooks");
    fs::create_dir_all(&webhooks).unwrap();
    fs::write(webhooks.join("app_function_env.rs"), "").unwrap();
    fs::write(
        root.join("webhooks.rs"),
        "mod app_function_env;\npub mod inline_one { }\n",
    )
    .unwrap();
    // `app_function` moved away; only its sibling `app_function_env` is left.
    assert!(resolve_in(&root, &["webhooks", "app_function"]).is_err());
    // A prefix of a real sibling is not that sibling.
    assert!(resolve_in(&root, &["webhooks", "app_func"]).is_err());
    assert!(resolve_in(&root, &["webhooks", "app_function_env"]).is_ok());
    // Inline declarations match as whole identifiers, in any visibility.
    assert!(resolve_in(&root, &["webhooks", "inline_one"]).is_ok());
    assert!(resolve_in(&root, &["webhooks", "inline"]).is_err());
    assert!(declares_mod("pub(crate) mod a {", "a"));
    assert!(declares_mod("    mod a;", "a"));
    assert!(!declares_mod("mod ab;", "a"));
    assert!(!declares_mod("// mod a;", "a"));
    fs::remove_dir_all(&root).ok();
}

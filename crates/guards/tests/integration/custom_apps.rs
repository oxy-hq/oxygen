//! The custom-apps crates, for every guard that is keyed on one of their paths.
//!
//! The custom-apps split cuts `oxy-api-custom-apps` and `oxy-custom-apps` into
//! many crates. A guard that pins `crates/api-custom-apps/src/…` silently stops
//! matching when the file moves, and a guard that stops matching fails OPEN.
//! So no guard names a custom-apps crate directory any more:
//!
//! - **The list** is `crates/route-catalog/custom_apps_crates.rs`, the one list
//!   (the route catalog's build script reads it too). A crate cut edits it once.
//! - **A pin** is the file's path inside a crate's `src`, crate-neutral:
//!   [`neutral`] turns `…/<custom-apps crate>/src/<rel>` into `@ca/<rel>`, and a
//!   guard compares that to a pin written `@ca/<rel>`. A file that moves between
//!   custom-apps crates under the same `src` path keeps matching; one whose
//!   in-crate path changes needs its pin edited, and fails loudly until it is.
//! - **A crate root** (`src/lib.rs`) is the one path that is the same in every
//!   crate, so it is never neutral: it keeps its crate directory.
//! - **Every pin must resolve to exactly one file** across the listed crates
//!   ([`resolve`], and each guard's own check that its pin matched): none is a pin
//!   that guards nothing, two is a pin that guards the wrong one too.
//!
//! The list itself is held complete by [`the_list_names_every_custom_apps_crate`].

use std::path::{Path, PathBuf};

#[allow(dead_code)]
mod list {
    include!("../../../route-catalog/custom_apps_crates.rs");
}

pub use list::NEUTRAL;

/// Every custom-apps crate directory name (under `crates/`), in the list's order.
pub fn crate_dirs() -> Vec<&'static str> {
    list::CUSTOM_APPS_CRATES.iter().map(|c| c.dir).collect()
}

/// The directories of the custom-apps crates that are HTTP surfaces (`oxy-api-*`).
pub fn surface_dirs() -> Vec<&'static str> {
    list::CUSTOM_APPS_CRATES
        .iter()
        .filter(|c| c.surface)
        .map(|c| c.dir)
        .collect()
}

/// `crates/<dir>/src` for every custom-apps surface crate: the request-path trees the
/// guards that walk handlers cover (`sentry_hub_scan`, as `handler_spawns` and
/// `undeclared_mounts_stay_diskless` do through [`surface_dirs`]). Fails like [`src_dirs`].
pub fn surface_src_dirs() -> Vec<PathBuf> {
    let crates = crates_dir();
    surface_dirs()
        .into_iter()
        .map(|dir| {
            let src = crates.join(dir).join("src");
            assert!(src.is_dir(), "{} is not a directory", src.display());
            src
        })
        .collect()
}

/// `crates/`.
fn crates_dir() -> PathBuf {
    crate::guards_root()
        .parent()
        .expect("crates/guards has a parent")
        .to_path_buf()
}

/// `crates/<dir>/src` for every custom-apps crate, `crates/`-rooted like
/// [`crate::guards_root`]'s parent. Fails if one is not a directory, so a
/// walk over them cannot quietly cover fewer crates.
pub fn src_dirs() -> Vec<PathBuf> {
    let crates = crates_dir();
    crate_dirs()
        .into_iter()
        .map(|dir| {
            let src = crates.join(dir).join("src");
            assert!(
                src.is_dir(),
                "{} is listed in crates/route-catalog/custom_apps_crates.rs but is not a \
                 directory: a walk over it would pass by finding nothing",
                src.display()
            );
            src
        })
        .collect()
}

/// `path` with the custom-apps crate it sits in made neutral (see
/// `list::neutral_custom_apps_path` in `custom_apps_crates.rs`, which the other
/// crates' guards share).
pub fn neutral(path: &str) -> String {
    list::neutral_custom_apps_path(path)
}

/// `labels` (paths as a guard labels them), each made neutral ([`neutral`]) unless
/// another label becomes the same: two crates' `usage/mod.rs` keep their own crates,
/// so a pin never names one of two files and a comparison of labels never mistakes
/// two files for one. Same length and order as `labels`.
pub fn neutral_unique(labels: &[String]) -> Vec<String> {
    let neutrals: Vec<String> = labels.iter().map(|l| neutral(l)).collect();
    neutrals
        .iter()
        .zip(labels)
        .map(|(n, raw)| {
            if n != raw && neutrals.iter().filter(|m| *m == n).count() > 1 {
                raw.clone()
            } else {
                n.clone()
            }
        })
        .collect()
}

/// Every file a neutral pin (`@ca/<rel>`) names across the listed crates.
pub fn find(pin: &str) -> Vec<PathBuf> {
    let rel = pin
        .strip_prefix(NEUTRAL)
        .unwrap_or_else(|| panic!("{pin} is not a neutral custom-apps pin (`{NEUTRAL}<path>`)"));
    let crates = crates_dir();
    crate_dirs()
        .into_iter()
        .map(|dir| crates.join(dir).join("src").join(rel))
        .filter(|p| p.is_file())
        .collect()
}

/// The file a neutral pin names: the one custom-apps source it resolves to.
/// Panics when it resolves to none or to several.
pub fn resolve(pin: &str) -> PathBuf {
    let mut hits = find(pin);
    match hits.len() {
        1 => hits.remove(0),
        0 => panic!(
            "the pin {pin} names no file in any custom-apps crate ({:?}): it moved or was \
             deleted, and the guard that holds it now guards nothing",
            crate_dirs()
        ),
        _ => panic!("the pin {pin} is ambiguous, it names {hits:?}"),
    }
}

/// The crate directory (under `crates/`) holding the file a neutral pin names.
pub fn crate_of(pin: &str) -> &'static str {
    let file = resolve(pin);
    crate_dirs()
        .into_iter()
        .find(|dir| file.starts_with(crates_dir().join(dir).join("src")))
        .expect("a resolved pin sits in a listed crate")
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

fn custom_apps_packages(dir: &Path, crates: &Path, out: &mut Vec<(String, bool)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if !path.is_dir()
            || name.starts_with('.')
            || matches!(name.as_str(), "src" | "tests" | "target" | "node_modules")
        {
            continue;
        }
        if let Ok(manifest) = std::fs::read_to_string(path.join("Cargo.toml"))
            && let Some(package) = package_name(&manifest)
            && package.contains("custom-apps")
        {
            out.push((
                path.strip_prefix(crates)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
                package.starts_with("oxy-api-"),
            ));
        }
        custom_apps_packages(&path, crates, out);
    }
}

/// The list is the crates: every package whose name contains `custom-apps` is on
/// it, and every entry is a directory holding such a package. A crate added by a
/// cut and left off the list would be walked by no guard.
#[test]
fn the_list_names_every_custom_apps_crate() {
    assert_eq!(
        src_dirs().len(),
        crate_dirs().len(),
        "every listed crate has a src directory"
    );
    let crates = crates_dir();
    let mut found = Vec::new();
    custom_apps_packages(&crates, &crates, &mut found);
    found.sort();
    // `surface` decides which guards walk a crate (`handler_spawns`, `sentry_hub_scan`,
    // `undeclared_mounts_stay_diskless`): an `oxy-api-*` crate listed `surface: false`
    // would drop out of all three silently.
    let surfaces: Vec<&str> = found
        .iter()
        .filter(|(_, api)| *api)
        .map(|(dir, _)| dir.as_str())
        .collect();
    let mut listed_surfaces = surface_dirs();
    listed_surfaces.sort_unstable();
    assert_eq!(
        surfaces, listed_surfaces,
        "`surface` in crates/route-catalog/custom_apps_crates.rs must be true for exactly the \
         `oxy-api-*` crates (left: those on disk, right: those flagged)"
    );
    let found: Vec<String> = found.into_iter().map(|(dir, _)| dir).collect();
    let mut listed: Vec<String> = crate_dirs().into_iter().map(String::from).collect();
    listed.sort();
    assert!(
        found.len() >= 4,
        "found only {found:?}: the scan is broken, and a list checked against it passes by \
         checking nothing"
    );
    assert_eq!(
        found, listed,
        "crates/route-catalog/custom_apps_crates.rs and the packages named `*custom-apps*` \
         under crates/ differ (left: on disk, right: listed). Add the new crate to the list \
         (and set `surface` for an `oxy-api-*`), or remove the deleted one"
    );
}

#[test]
fn colliding_labels_keep_their_crate() {
    let labels: Vec<String> = [
        "../api-custom-apps/src/usage/mod.rs",
        "../custom-apps/src/usage/mod.rs",
        "../api-custom-apps/src/admin/x.rs",
        "../api-slack/src/y.rs",
    ]
    .map(String::from)
    .to_vec();
    assert_eq!(
        neutral_unique(&labels),
        [
            "../api-custom-apps/src/usage/mod.rs",
            "../custom-apps/src/usage/mod.rs",
            "@ca/admin/x.rs",
            "../api-slack/src/y.rs"
        ]
    );
}

#[test]
fn neutral_paths_are_crate_agnostic_and_keep_crate_roots() {
    assert_eq!(
        neutral("crates/api-custom-apps/src/admin/x.rs"),
        "@ca/admin/x.rs"
    );
    assert_eq!(neutral("../api-custom-apps-agent/src/a/b.rs"), "@ca/a/b.rs");
    assert_eq!(neutral("custom-apps/src/core/gate.rs"), "@ca/core/gate.rs");
    assert_eq!(neutral("@ca/core/gate.rs"), "@ca/core/gate.rs");
    assert_eq!(
        neutral("../api-custom-apps/tests/integration/x.rs"),
        "@ca-tests/integration/x.rs"
    );
    // A crate root is the same path in every crate: it stays qualified.
    assert_eq!(
        neutral("../api-custom-apps/src/lib.rs"),
        "../api-custom-apps/src/lib.rs"
    );
    // Not a custom-apps crate.
    assert_eq!(neutral("../api-slack/src/x.rs"), "../api-slack/src/x.rs");
    // `custom-apps` is a whole directory name, not a substring match.
    assert_eq!(
        neutral("../api-custom-apps-extra/src/x.rs"),
        "../api-custom-apps-extra/src/x.rs"
    );
}

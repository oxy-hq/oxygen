//! Reading a custom-apps source file by its path inside a crate's `src`, whichever
//! custom-apps crate holds it (`custom_apps_crates.rs` is the one list). The
//! sandbox-agent stack tests pin handler files by name; a crate cut that moves
//! one into another custom-apps crate must not leave them reading nothing.
//!
//! Fails closed: a file found in no listed crate, or in more than one, panics
//! naming the crates searched.

use std::path::PathBuf;

#[allow(dead_code)]
mod list {
    include!("../../custom_apps_crates.rs");
}

fn crates_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The directory (under `crates/`) of the one custom-apps crate whose `src` holds `rel`.
pub fn crate_holding(rel: &str) -> &'static str {
    let holders: Vec<&'static str> = list::CUSTOM_APPS_CRATES
        .iter()
        .map(|c| c.dir)
        .filter(|dir| crates_dir().join(dir).join("src").join(rel).is_file())
        .collect();
    match holders.as_slice() {
        [one] => one,
        [] => panic!(
            "no custom-apps crate holds src/{rel} (searched {:?}): the file moved out of the \
             crates in custom_apps_crates.rs, or the list lost its crate",
            list::CUSTOM_APPS_CRATES
                .iter()
                .map(|c| c.dir)
                .collect::<Vec<_>>()
        ),
        many => panic!("src/{rel} is in more than one custom-apps crate: {many:?}"),
    }
}

/// The text of `src/<rel>` in the custom-apps crate that holds it.
pub fn source(rel: &str) -> String {
    let path = crates_dir().join(crate_holding(rel)).join("src").join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// The text of `src/lib.rs` of the crate that holds `anchor`: the router a handler
/// file is mounted from.
pub fn lib_of_crate_holding(anchor: &str) -> String {
    let path = crates_dir().join(crate_holding(anchor)).join("src/lib.rs");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

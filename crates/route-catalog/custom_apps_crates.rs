// The custom-apps crates: THE one list. `include!`d (never `mod`ded) by
// `build_route_catalog.rs` (its `SOURCE_DIRS` / `DOC_DIRS`), by this crate's
// tests, and by `oxy-guards` (`tests/integration/custom_apps.rs`, which every
// path-keyed guard reads through). A crate cut or move of the custom-apps split
// edits this list and nothing else path-keyed; `oxy-guards`' `custom_apps::
// the_list_names_every_custom_apps_crate` fails if a crate whose package name
// contains `custom-apps` is missing from it, or an entry has no crate.
//
// It lives here, not in `oxy-guards`, because the build script cannot depend on
// a test crate and `oxy-guards` depends on nothing it scans: a change to this
// file re-runs this crate's tests, which the test selection runs on its own
// changes.
//
// Entries are directory paths under `crates/` (the folder move of phase D
// changes them here, once, to `custom-apps/<role>`; a multi-segment `dir` is
// matched as a run of whole segments), in the order the route catalog lists them.

/// One custom-apps crate.
pub struct CustomAppsCrate {
    /// Its directory under `crates/`.
    pub dir: &'static str,
    /// Whether it is an HTTP surface (`oxy-api-*`): mounts routes, is a route-catalog
    /// source and doc tree, and is walked by the guards that cover the request path
    /// (`handler_spawns`, `sentry_hub_scan`, `undeclared_mounts_stay_diskless`). The
    /// core (`oxy-custom-apps`) is not. The rest (`env_reads`, `compiled_reader`, the
    /// `@ca/` pins) read every crate on the list.
    pub surface: bool,
}

pub const CUSTOM_APPS_CRATES: &[CustomAppsCrate] = &[
    CustomAppsCrate {
        dir: "custom-apps/api",
        surface: true,
    },
    // The custom-app data plane and agent surface, cut out of the crate above in
    // domain CA3 (2026-12-02).
    CustomAppsCrate {
        dir: "custom-apps/api-agent",
        surface: true,
    },
    CustomAppsCrate {
        dir: "custom-apps/api-build-checks",
        surface: true,
    },
    // The environments (sandboxes, secrets, migrations, non-production,
    // schedules, the staging held list), cut out in custom-apps split C6.
    CustomAppsCrate {
        dir: "custom-apps/api-environments",
        surface: true,
    },
    // App events and the OLTP change stream, cut out of the first crate in
    // custom-apps split C5.
    CustomAppsCrate {
        dir: "custom-apps/api-data",
        surface: true,
    },
    // The publish saga, cut out of `api-custom-apps` in custom-apps split C10b.
    CustomAppsCrate {
        dir: "custom-apps/api-publish",
        surface: true,
    },
    // The serve surface (`/customer-apps/{*path}`, health, the custom-domain
    // handoff, the live tail), cut out of `api-custom-apps` in custom-apps split C7.
    CustomAppsCrate {
        dir: "custom-apps/api-serve",
        surface: true,
    },
    // The functions surface (the host, its V8 runtime, the job executor, the
    // webhooks), cut out of `api-custom-apps` in custom-apps split C8.
    CustomAppsCrate {
        dir: "custom-apps/api-functions",
        surface: true,
    },
    // The launcher (the person's apps and appearance, the home widgets, the
    // workspace app list, the shell context, the debug snapshot and the event
    // ingest), cut out of `api-custom-apps` in custom-apps split C11a.
    CustomAppsCrate {
        dir: "custom-apps/api-launcher",
        surface: true,
    },
    // The read-backs, Run now, the app-data browser, the data flow, the OLTP
    // change stream and the operator logs, cut out of `api-custom-apps` in
    // custom-apps split C11b.
    CustomAppsCrate {
        dir: "custom-apps/api-operate",
        surface: true,
    },
    CustomAppsCrate {
        dir: "custom-apps/core",
        surface: false,
    },
    // The domain's kernel vocabulary and driver ports (T0), custom-apps
    // contracts PR1.
    CustomAppsCrate {
        dir: "custom-apps/contracts",
        surface: false,
    },
    // App events and the OLTP change stream's vocabulary, cut out of the core
    // in custom-apps split C2.
    CustomAppsCrate {
        dir: "custom-apps/core-data",
        surface: false,
    },
    // The function runtime's vocabulary (environment policy, log line, live
    // tail's producing half, the FunctionRuns port), cut out of the core in
    // custom-apps split C3.
    CustomAppsCrate {
        dir: "custom-apps/core-runtime",
        surface: false,
    },
    // The function host (the ctx.* bindings, ProjectFunctionHostFactory), cut out
    // of the functions surface in custom-apps functions split F5. It mounts no
    // route; the guards that walk the request path name it themselves.
    CustomAppsCrate {
        dir: "custom-apps/host",
        surface: false,
    },
    // The V8 isolates Oxy Functions run in (the function runtime, the decision
    // isolate, admission), cut out of `api-custom-apps-functions` in custom-apps
    // functions split F4. An adapter with no routes.
    CustomAppsCrate {
        dir: "custom-apps/isolate",
        surface: false,
    },
    // The demo seed's custom-app half, cut out of `api-custom-apps` in
    // custom-apps split C11c. It mounts no route.
    CustomAppsCrate {
        dir: "custom-apps/seed",
        surface: false,
    },
];

/// The marker a neutral `src` path starts with.
pub const NEUTRAL: &str = "@ca/";

/// The marker a neutral `tests` path starts with (`@ca-tests/integration/x.rs`).
pub const NEUTRAL_TESTS: &str = "@ca-tests/";

/// `path` with the custom-apps crate it sits in made neutral, so a guard's pin names
/// a file by its path inside a crate, whichever custom-apps crate holds it: the first
/// `<custom-apps crate dir>/src/` segment pair and everything before it become
/// [`NEUTRAL`] (`../custom-apps/api/src/admin/x.rs`, `crates/custom-apps/core/src/admin/x.rs`
/// and `custom-apps/api/src/admin/x.rs` are all `@ca/admin/x.rs`), and `…/tests/`
/// becomes [`NEUTRAL_TESTS`]. A path in no custom-apps crate, a crate root (`lib.rs`,
/// the same name in every crate) and an already-neutral path come back unchanged.
/// Two files in two crates can share a neutral path (`usage/mod.rs` today): a guard
/// that compares labels must see that (`oxy-guards`' `custom_apps::neutral_unique`,
/// or a count of the files a pin matched).
pub fn neutral_custom_apps_path(path: &str) -> String {
    neutral_path_in(path, CUSTOM_APPS_CRATES.iter().map(|c| c.dir))
}

/// [`neutral_custom_apps_path`] over any list of crate directories. A directory may
/// have several segments (`custom-apps/api`, once the phase-D folder move folds the
/// crates into one folder): it matches only as that whole run of path segments,
/// followed by `src` or `tests`. Matching one segment against a two-segment `dir`
/// would neutralize nothing, and every `@ca/` pin would stop matching its file.
pub fn neutral_path_in<'a>(path: &str, dirs: impl Iterator<Item = &'a str> + Clone) -> String {
    if path.starts_with(NEUTRAL) || path.starts_with(NEUTRAL_TESTS) {
        return path.to_string();
    }
    let parts: Vec<&str> = path.split('/').collect();
    for i in 0..parts.len() {
        for dir in dirs.clone() {
            let segs: Vec<&str> = dir.split('/').collect();
            let end = i + segs.len();
            // The crate directory, then `src`/`tests`, then at least one more segment.
            if end + 1 >= parts.len() || parts[i..end] != segs[..] {
                continue;
            }
            let marker = match parts[end] {
                "src" => NEUTRAL,
                "tests" => NEUTRAL_TESTS,
                _ => continue,
            };
            let rest = parts[end + 1..].join("/");
            if rest == "lib.rs" {
                return path.to_string();
            }
            return format!("{marker}{rest}");
        }
    }
    path.to_string()
}

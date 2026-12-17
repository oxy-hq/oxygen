//! Source scans of the long-lived commands' boot paths. Each asserts a call
//! that must sit on a boot path, which needs a database to run but which the
//! source states directly. They lived in `oxy-app` beside what they guard
//! until the commands moved here.
//!
//! # The span channel
//!
//! `main.rs` installs the `SpanCollectorLayer` for its server commands and
//! parks the receiver of an UNBOUNDED channel; only `crate::observability_boot::finalize` ever
//! reads it. A command in that list without a `finalize` keeps every span it
//! closes for as long as it runs. `oxy worker` shipped exactly that way: its
//! latency worker closes a `driver_tick` span every poll, and prod worker pods
//! grew ~10 MiB/h until the 1 GiB limit OOM-killed them — while every custom-app
//! function it ran recorded no event and no log line, because `finalize` is
//! also what installs those sinks.
//!
//! Source scans, like `every_long_running_entry_point_declares_its_role`: the
//! entry points need a database to run, and the property is "this call is on
//! the boot path", which the source states directly.

/// The bodies of `oxy serve` and `oxy worker`, `oxy-commands`' since domain
/// G-root-a part 2 (audit B7). Each reaches `finalize` through its host's
/// `finalize_observability`, which [`HOST_FINALIZES`] pins to the real call.
const SERVE_BODY: &str = include_str!("../../../composition/commands/src/serve.rs");
const WORKER_BODY: &str = include_str!("../../../composition/commands/src/worker.rs");

/// The server commands, and where each one's boot reaches `finalize`.
///
/// `start` has no call of its own: it boots Postgres (and ClickHouse) and then
/// runs `oxy serve`'s boot in-process, so its row asserts that delegation and
/// the `serve` row covers the call.
const DRAINS: &[(&str, &str, &str, &str)] = &[
    (
        "serve",
        SERVE_BODY,
        "pub async fn start_server_and_web_app(",
        "host.finalize_observability().await",
    ),
    (
        "start",
        include_str!("start.rs"),
        "fn start_database_and_server(",
        "start_server_and_web_app(",
    ),
    (
        "worker",
        WORKER_BODY,
        "pub async fn run_worker(",
        "host.finalize_observability().await",
    ),
    (
        "decision-run",
        include_str!("decision_run.rs"),
        "fn run_decision_run(",
        "observability_boot::finalize().await",
    ),
];

const MAIN_RS: &str = include_str!("../main.rs");

/// The hosts `oxy-server` hands the serve and worker bodies: each one's
/// `finalize_observability` is the real `observability_boot::finalize` call.
const HOST_FINALIZES: &[(&str, &str)] = &[
    ("serve", include_str!("serve.rs")),
    ("worker", include_str!("worker.rs")),
];

#[test]
fn each_host_finalizes_for_real() {
    for (command, src) in HOST_FINALIZES {
        let body = method_body(src, "async fn finalize_observability(")
            .unwrap_or_else(|| panic!("`oxy {command}`'s host has no `finalize_observability`"));
        assert!(
            body.contains("crate::observability_boot::finalize().await"),
            "`oxy {command}`'s host answers `finalize_observability` without calling \
             `observability_boot::finalize`, so its body's call drains nothing"
        );
    }
}

#[test]
fn every_command_that_collects_spans_drains_them() {
    let collecting = server_commands(MAIN_RS);
    let mut draining: Vec<String> = DRAINS.iter().map(|(cmd, ..)| cmd.to_string()).collect();
    draining.sort_unstable();
    assert_eq!(
        collecting, draining,
        "`main.rs`'s `server_command` decides which commands get the span layer; \
         every one of them needs a row here naming where its boot calls \
         `observability_boot::finalize`, or its span channel is never read"
    );

    for (command, src, entry, call) in DRAINS {
        let body = fn_body(src, entry)
            .unwrap_or_else(|| panic!("`oxy {command}`: `{entry}` not found — update DRAINS"));
        assert!(
            body.contains(call),
            "`oxy {command}` installs the span layer but its boot (`{entry}`) never \
             reaches `{call}`: the channel is unbounded and nothing drains it, so the \
             process holds every span it closes, and custom-app events and logs from \
             it are dropped"
        );
    }
}

/// Where in `run_worker` matters too: `finalize` installs the custom-app sinks,
/// and `record_event` is a silent no-op until it has. The runtime and the run
/// drivers are what execute function invocations on a worker.
///
/// The run drivers start in `spawn_worker_run_drivers` (out of `run_worker`
/// since depth agentic-4 B1, which builds the driver ports beside them), so
/// its call is the point that must come after `finalize`.
#[test]
fn the_worker_drains_before_it_can_run_anything() {
    let body = fn_body(WORKER_BODY, "pub async fn run_worker(")
        .expect("oxy-commands' worker.rs has no `fn run_worker`");
    let at = |needle: &str| {
        body.find(needle)
            .unwrap_or_else(|| panic!("`{needle}` not in run_worker"))
    };
    let finalize = at("host.finalize_observability().await");
    // What those two host calls are: the runtime and the run drivers for real.
    let host = include_str!("worker.rs");
    assert!(
        method_body(host, "    async fn start_runtime(")
            .is_some_and(|b| b.contains("WorkerRuntime::start(")),
        "the worker host's `start_runtime` must start the `WorkerRuntime`"
    );
    assert!(
        method_body(host, "    fn spawn_run_drivers(")
            .is_some_and(|b| b.contains("spawn_worker_run_drivers(")),
        "the worker host's `spawn_run_drivers` must spawn the run drivers"
    );
    assert!(
        finalize < at(".start_runtime(") && finalize < at("host.spawn_run_drivers("),
        "`run_worker` must call `observability_boot::finalize` before it starts the \
         runtime and the run drivers, or the first invocations record nothing"
    );
}

/// The fleet jobs (storage sweeper, usage-backfill sweep, bucket lifecycle
/// check, audit anchor) ran only on the singleton `ide` pod; once prod scaled
/// it to zero they ran nowhere, with nothing failing. On a split fleet the
/// worker is the only process that runs singleton work, so `run_worker` must
/// refuse to boot without them and must start them — and the composition must
/// hand them in.
#[test]
fn the_worker_requires_and_starts_the_fleet_jobs() {
    let body = fn_body(WORKER_BODY, "pub async fn run_worker(")
        .expect("oxy-commands' worker.rs has no `fn run_worker`");
    let at = |needle: &str| {
        body.find(needle)
            .unwrap_or_else(|| panic!("`{needle}` not in run_worker"))
    };
    // The checks run in `WorkerSeams::require_and_install`, which the host's
    // `require_and_install` calls first thing in `run_worker`.
    let checks = method_body(include_str!("worker.rs"), "    fn require_and_install(")
        .expect("worker.rs has no `fn require_and_install(`");
    assert!(
        checks.contains("require_fleet_jobs(&self.fleet_jobs)"),
        "`require_and_install` must refuse a composition without the fleet jobs"
    );
    let host = method_body(include_str!("worker.rs"), "    fn start_fleet_jobs(")
        .expect("worker.rs has no host `fn start_fleet_jobs(`");
    assert!(
        host.contains("drivers::fleet_jobs::start_fleet_jobs(")
            && host.contains("&self.seams.fleet_jobs"),
        "the worker host's `start_fleet_jobs` must start the composition's fleet jobs"
    );
    assert!(
        strip_line_comments(include_str!("worker.rs")).contains("self.seams.require_and_install()"),
        "the worker host's `require_and_install` must run the seams' checks"
    );
    assert!(
        at("host.require_and_install()") < at(".start_runtime("),
        "`run_worker` must refuse a composition without the fleet jobs before it starts"
    );
    assert!(
        at(".start_runtime(") < at("start_fleet_jobs(host.as_ref(),"),
        "`run_worker` must start the fleet jobs once the runtime's DB handle exists"
    );
    // Through `oxy-commands`' gate, which leaves them out on the airway pool
    // only: it must call the host's `start_fleet_jobs`, and decide by
    // `duties_for` alone, whose `fleet_jobs` is true on every node but the
    // pool (`every_other_node_keeps_every_duty`, oxy-commands).
    let gate = fn_body(WORKER_BODY, "\nfn start_fleet_jobs(")
        .expect("oxy-commands' worker.rs has no `fn start_fleet_jobs` gate");
    assert!(
        gate.contains("if duties_for(role, Pools::current()).fleet_jobs {")
            && gate.contains("host.start_fleet_jobs(runtime, shutdown);"),
        "the fleet-jobs gate must start the host's fleet jobs unless `duties_for` says \
         this worker is the airway pool"
    );
    let dispatch = fn_body(include_str!("mod.rs"), "pub async fn run(")
        .expect("mod.rs has no `pub async fn run(`");
    assert!(
        dispatch.contains("fleet_jobs: seams.fleet_jobs"),
        "the `worker` arm must hand `run_worker` the composition's fleet jobs"
    );
}

/// `oxy serve` starts its boot jobs itself, from the state the router builders
/// hand back (decompose BL-W, 2026-11-23). The builders' half — that none of
/// them starts anything — is `oxy-app`'s `boot_guard_tests`; this is the other
/// half: serve still starts every job, after the router that owns the state is
/// built, in the order the builders started them.
#[test]
fn serve_starts_the_boot_jobs_after_building_the_router() {
    let serve = include_str!("serve.rs");
    let boot = include_str!("serve_background.rs");
    let body =
        |src: &str, sig: &str| fn_body(src, sig).unwrap_or_else(|| panic!("`{sig}` not found"));
    assert!(
        body(serve, "async fn create_web_application(")
            .contains("serve_background::api_router_and_boot("),
        "`serve` must build its main router through `api_router_and_boot`, which \
         starts the boot jobs; `api_router` alone starts none"
    );
    assert!(
        body(serve, "async fn create_internal_application(")
            .contains("serve_background::internal_api_router_with_hook("),
        "`serve` must build its internal router through \
         `internal_api_router_with_hook`, which spawns its shutdown hook"
    );
    let in_order = |sig: &str, calls: &[&str]| {
        let text = body(boot, sig);
        let at: Vec<usize> = calls
            .iter()
            .map(|c| {
                text.find(c)
                    .unwrap_or_else(|| panic!("`{c}` not in `{sig}`"))
            })
            .collect();
        assert!(
            at.windows(2).all(|w| w[0] < w[1]),
            "`{sig}` must call {calls:?} in that order"
        );
    };
    in_order(
        "pub(crate) async fn api_router_and_boot(",
        &[
            "SeamJobs::take(",
            "api_router_with_state(",
            "boot.start(jobs)",
        ],
    );
    in_order(
        "pub(crate) async fn internal_api_router_with_hook(",
        &["internal_api_router(", "spawn_shutdown_hook(agentic_state)"],
    );
    in_order(
        "impl ServeBoot {",
        &[
            "self.start_drivers(",
            "self.start_maintenance(",
            "self.start_surface_jobs(",
            "self.start_camera_loops(",
            "install_global_ticks(",
            "spawn_recovery(",
            "spawn_shutdown_hook(",
            "spawn_compile_maintenance(",
            "spawn_audit_prune_loop(",
            "spawn_token_usage_flush(",
            "(job.start)(",
            "start_fleet_jobs(",
            "stale::spawn(",
            "log_retention::spawn(",
            "rollouts::spawn(",
            "alerts::spawn(",
            "ingest_buffer::spawn(",
        ],
    );
}

/// The commands `server_command` matches, sorted: the string literals of its
/// `matches!(*a, "serve" | …)`.
fn server_commands(main_rs: &str) -> Vec<String> {
    let body = fn_body(main_rs, "fn server_command(").expect("main.rs has no `fn server_command(`");
    let arm = body
        .split_once("matches!(")
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(arm, _)| arm)
        .expect("`server_command` no longer uses `matches!` — update this parser");
    let mut commands: Vec<String> = arm
        .split('"')
        .skip(1)
        .step_by(2)
        .map(String::from)
        .collect();
    assert!(!commands.is_empty(), "parsed no commands from `{arm}`");
    commands.sort_unstable();
    commands
}

/// The text of the top-level `fn` whose signature starts with `signature`, up to
/// its closing brace in column 0 — comments stripped, so a guard cannot be
/// satisfied by prose about the call (both `worker.rs` and `serve.rs` explain
/// `finalize` in comments right next to it).
fn fn_body(src: &str, signature: &str) -> Option<String> {
    let code = strip_line_comments(src);
    let start = code.find(signature)?;
    let len = code[start..].find("\n}").unwrap_or(code.len() - start);
    Some(code[start..start + len].to_string())
}

/// The text of the indented `fn` (a method in an `impl`) whose signature
/// contains `signature`, up to its closing brace at four spaces — comments
/// stripped, like [`fn_body`].
fn method_body(src: &str, signature: &str) -> Option<String> {
    let code = strip_line_comments(src);
    let start = code.find(signature)?;
    let len = code[start..].find("\n    }").unwrap_or(code.len() - start);
    Some(code[start..start + len].to_string())
}

/// Drop `//` comments. Crude — it does not understand strings or block
/// comments — and the failure direction is safe: stripping too much can only
/// make a guard stricter.
fn strip_line_comments(src: &str) -> String {
    src.lines()
        .map(|l| l.find("//").map_or(l, |i| &l[..i]))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every process that serves requests or drains work must declare its role.
///
/// The failure mode is the reason this is a source scan rather than a call
/// test: `current_process_role()` falls back to `Role::All` when nothing set
/// the `OnceLock`, and `All` is the value that means "this node owns the
/// workspace files". So omitting the call is silent — the process comes up and
/// claims a filesystem it does not have.
///
/// `oxy worker` did exactly that. Three separate reads take the wrong branch on
/// a standalone worker as a result: `OxyProjectContext::context_root` globs an
/// absent working copy instead of materialising the boundary (the "no databases
/// configured" failure its own comment names), the workspace middleware
/// publishes the `WorkingCopy` extension, and a missing root reads as
/// "materializing" rather than as a worker's normal state.
///
/// A new long-running entry point belongs in this list.
#[test]
fn every_long_running_entry_point_declares_its_role() {
    // A prefix, so `_with_default` counts: `oxy worker` declares `Worker` when
    // `OXY_ROLE` is unset, and matching the bare `()` form would have made this
    // guard fail for a call that is MORE correct than the one it was written
    // against.
    const INIT: &str = "init_process_role_from_env";
    // The bodies (`oxy-commands`, domain G-root-a part 2) declare it through
    // their host, whose `init_config_and_role` is the call checked below.
    for (command, body) in [("oxy serve", SERVE_BODY), ("oxy worker", WORKER_BODY)] {
        assert!(
            strip_line_comments(body).contains("host.init_config_and_role()?"),
            "`{command}`'s body never asks its host to declare the process role"
        );
    }
    for (command, src) in [
        ("oxy serve", include_str!("serve.rs")),
        ("oxy worker", include_str!("worker.rs")),
    ] {
        // Comments stripped first. `worker.rs` carries a NOTE block explaining
        // why a SECOND bare init must never come back, and that prose contains
        // this very literal — so without stripping, deleting the real call
        // would leave this guard green. A test satisfied by a comment about
        // the thing is not a test of the thing.
        let src = &strip_line_comments(src);
        assert!(
            src.contains(INIT),
            "`{command}` never calls `{INIT}`, so `current_process_role()` \
             answers `All` for it — the role that owns the workspace files. \
             Nothing fails loudly; the pod just starts describing itself wrong.",
        );
    }
}

/// `oxy worker` must seed the role EXACTLY once, and with an explicit default.
///
/// The bug this pins actually shipped: main's #2822 added
/// `_with_default(Worker)` while this branch had already added a bare
/// `init_process_role_from_env()` below it. They do not conflict textually, so
/// the merge kept both — and the second is not idempotent. `PROCESS_ROLE` is a
/// `OnceLock` so the role stays `Worker`, but `set_process_owns_workspace_files`
/// is an `AtomicBool::store`, and the bare form resolves `Role::All` when
/// `OXY_ROLE` is unset, storing `true` over the `false` written moments before.
///
/// The pod then answers `process_can_compile() == false` (reads the `OnceLock`)
/// and `process_owns_workspace_files() == true` (reads the atomic) — the exact
/// split-brain the role manifest exists to prevent, and worse than either end
/// alone because the two disagree.
#[test]
fn oxy_worker_seeds_the_role_once_and_never_with_the_bare_default() {
    let src = strip_line_comments(include_str!("worker.rs"));
    assert!(
        src.contains("init_process_role_from_env_with_default("),
        "`oxy worker` must declare its role explicitly; running the command IS \
         the declaration."
    );
    // The bare form, as a call. `_with_default(` does not match this because
    // the next char after the fn name is `_`, not `(`.
    assert!(
        !src.contains("init_process_role_from_env()"),
        "`oxy worker` calls the bare `init_process_role_from_env()` as well as \
         `_with_default`. That is not a harmless duplicate: the bare form \
         resolves `Role::All` when `OXY_ROLE` is unset, and its \
         `set_process_owns_workspace_files(true)` overwrites the `false` the \
         explicit call just stored — leaving the process claiming a workspace \
         working copy it does not have."
    );
}

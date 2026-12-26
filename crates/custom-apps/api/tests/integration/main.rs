//! Custom Apps platform tests — access control, visibility, the compile/serve
//! boundary, cache invalidation, the seeded example app, and Oxy Functions.
//!
//! One binary for the whole domain; see `tests/authz/main.rs` for why. Add a
//! case as a `mod` here rather than a new `tests/*.rs`.
//!
//! Oxy Functions are tested in layers; the isolate's own unit tests (over a
//! `MockHost`) live in `oxy-custom-apps-isolate`'s `runtime/tests.rs`. Here:
//!
//! | Module | Proves |
//! | ------ | ------ |
//! | `warehouse_writes_on_engines` | host writes land on real engines — Rust to host, no V8 |
//! | `function_read_plane_host` | the function read plane's host hooks: a `readOnly` function's read set per plane (OLTP and lake checked against a catalog, warehouse and semantic SQL taken as named, a rollup capped), each reason a result is not cached, and what a committed write invalidates — its table, its schema when it cannot be vouched for, the project for a schema change — announced once when the invocation ends, through a real host over DuckDB |
//! | `custom_apps_publish_function_artifacts` | a bundle declaring functions it lacks is refused |
//! | `custom_apps_publish_machine` | a trusted (OIDC) publish records its build with no user, attributed to its workflow |
//! | `publish_attempts` | every publish that reaches the pipeline leaves one attempt row with its stage timings — a refusal at `admit` or `inflate` names that stage and keeps its error, a new app's failed first publish leaves none; the console reads them newest first; each outcome is kept to its newest `KEEP_ATTEMPTS` |
//! | `function_failure_alerts` | the pager's SQL over invocation rows inserted by hand |
//! | `app_events_outbox` | the org store's `oxy_events.outbox`: a writer publishes only through the definer function, which records its role; it cannot read, write or create in `oxy_events` itself, the analyst and `PUBLIC` cannot publish; a writer's repeated id keeps one row, while another writer's row under the same id does not block the publish (the key is `(writer_role, id)`) and a claim marks relayed only its own rows; a rolled-back publish leaves nothing; a second claim skips the rows the first holds, a relayed row stays as the body's log and is never claimed again, and a discarded one is deleted; `ensure_publishable` brings a version-4 store current, and remembers a grant but never a refusal, and `forget_publishable` makes it grant again; the grant audit passes a writer holding exactly that door (so it re-provisions and rotates) and reports the door in the analyst's or `PUBLIC`'s hands, or a writer reaching past it; the definer refuses data over 64 KiB as `jsonb` text, the relay's own limit; the host's measure of a payload (`jsonb_text_len`) is Postgres's own `octet_length(($1::jsonb)::text)` for every number shape (`1e300`, `5e-324`, `-0.0`, …), string escape and nesting, and a claim reads the length the host measured; a claim whose marking fails frees its rows at once (an explicit `ROLLBACK`); only rows another claim holds count as left waiting, read in the claim's own snapshot, never a row committed after it; the definer stores the host's 32-byte provenance MAC and refuses any other, and a version-5 store loses the unsigned signature on its first grant (platform step 6) |
//! | `app_events_publish` | `ctx.events.publish` writes one outbox row as the app's writer role, under the id the relay derives, rooted at its invocation (or chained to the event it handles, which the host is handed), whose body `read_body` reads back and whose size the host measured as the store does, and queues the relay; every publish marks the org's outbox in the platform, a handle's even when its transaction is thrown away, and again at its commit, so a pass that drained the mark in between leaves it due; a schema mismatch names the field's path and the keyword, never its value; `tx.events.publish` writes it on the handle's own connection, visible and nudged only once the app's transaction commits, and gone with it when the handler throws; a repeated key keeps one row and commits the transaction repeating it; the org flag, an undeclared or unpublishable name, a bad key or delay, a payload over 64 KiB in bytes (as the store writes it: `1e300` ×250 included, a handle staying usable), depth 9 and an org with no store are refused before anything is written; the definer's own size refusal reaches the app as `EventTooLarge`; a payload holding U+0000 in a string or a key (`EventPayloadInvalid`), or a key holding it, is refused before anything is sent, a handle staying usable; options cannot change a handle's id or the type; a stale grant is granted again and the publish retried once; `ctx.oltp` SQL naming `oxy_events` is refused; a staging publish is held without a branch and lands in the branch's outbox with one, granted on the branch (never production's store), marked and queuing staging's relay; every host publish (outside a transaction, on a handle, chained from an event) carries the host's provenance MAC and relays without a relay error |
//! | `app_events_gate` | a promoting publish or promote that removes an event type, or changes its schema incompatibly, is refused while a production function listens to it (naming the listener); `break_listeners` ships it and writes an `app.event_listeners_broken` audit row naming each; a staging-only listener only warns; a rollback is never refused; an additive schema change passes; with `app_events` off for the org the gate refuses and warns nothing, so a promote over a would-be-broken listener goes ahead |
//! | `app_events_subscriptions` | a promoted build's `on` registers one row per function and event type, the next build without it retires them, a draft registers nothing in production, a sandbox's teardown retires only its own rows, and `listeners` filters by org, environment and type |
//! | `app_events_relay` | the relay stores each outbox row's metadata once in `app_events` (never its body: no `data` column, and a body Rust cannot decode relays like any other) and fans it out, one delivery per listener with an `event` task carrying the envelope with `data: null` and its delivery (whose `run_id` names the task's run), before the row is marked relayed and kept as the body's log: again after a crash or beside a concurrent relay it adds nothing; an event nobody listens to is stored; an event at an older recorded revision still delivers after a newer one goes live; an undeclared name, a revision recorded for no version of the event, a production-store row claiming another environment, or a row whose id is not the one the relay derives (stored under the derived id, so the real event still delivers, even beside another writer's row holding its id) is stored with `relay_error` and not delivered; a payload over the 64 KiB limit (as `jsonb` text) is stored with its size and `relay_error`, delivered to nobody, and leaves the claim set with its batch; a row from a writer with no app is dropped and its body deleted, as is a row stored under another id; a full batch queues the next relay and leaves the outbox mark due, a pass that empties it marks it drained; outside production a listener whose switch is off or that lacks the environment is held; `delaySeconds` delays the task; listeners retry 5 times by default; the nudge queues one relay per org and environment; a pass for an org with `app_events` off relays nothing and never connects to its store; a pass for a branch environment in an org with no staging branch drains its mark quietly, and one for a name that is no environment does nothing and succeeds; the sweep queues one for a mark of any environment with a store (production, staging, a sandbox) published since its last drain and over a minute old, passing a name that is no environment by, and never connects to the store of an org with the flag off, no mark, or a drained mark; the stale alarm reads how long work has waited (`pending_since`): a relay failing on every pass reopens its mark (published now, so a pass that began before the failure cannot drain it) and alarms past five minutes while the sweep keeps queueing it, publishes into a waiting outbox keep its wait, and a drain clears it; a pass that left rows waiting (held by another pass, or past a full batch) never drains, and the wait follows the oldest row actually waiting (its age measured in the store), so overlapping passes under steady publishing never pin it while a hung holder or a 500+ backlog still alarms; a short pass with a publish since moves the wait up to its start; retention, connected to an org's store anyway, also deletes relayed bodies no event points at once relayed over 31 days ago, never a younger or a waiting one; a relayed body stays in the org's store until retention deletes it with the event, and retention keeps an event whose store it cannot reach; a row whose provenance MAC is not the host's over its fields — app SQL forging the actor or the root, a signed row whose causation changed afterwards, a row app SQL wrote while the flag was off — is stored `unverified_provenance`, delivered to nobody and its body kept; a completed sweep publishes the outbox's health gauges (oldest wait, stale, last run) |
//! | `app_events_branches` | the org's OLTP staging branch as staging's and the sandboxes' outbox: a branch cut before the outbox (platform step 5) gets it on its first grant or claim, from the version its row records; a grant on production's store is none on the branch, which gets its own, accepted by the grant audit, and a forgotten one is made again there; a branch row claiming production, or a sandbox the publisher has not got there, is stored as staging's with `relay_error` and delivered to nobody; a mark with nothing waiting drains on its first relay; a staging event reaches a staging listener whose switch is on, end to end (the body read from the branch), and is held with it off; `dev-x` reaches `dev-x` only, held for an app whose subscription outlived its `dev-x` and nothing for an app without one; a staging event never reaches production; a sandbox listener that always throws ends `dead` with every attempt recorded; a sandbox's teardown stands once the branch is gone, where a body read finds nothing and a delete deletes nothing; a sandbox on an OLTP branch of its own publishes through the host into that branch, its event relayed from there and delivered to its listener in that sandbox (the body read from the branch), while a row in that branch claiming staging or production is stored as the sandbox's and quarantined |
//! | `app_events_api` | the staff endpoints `oxyc events` calls, through `public_routes()`: `types` with each listener's health and provenance; an event with its deliveries, attempts, causation and its body read from the org's store (or why not); `find`, `?root=`, `feed` and `dead` (grouped by error signature); redeliver (one event or in bulk, spread at 10 a second per listener, a fresh attempt budget on the same delivery), replay (retained events whose body is kept, checked in one query per store: a mix of kept and purged bodies replays the kept and counts the rest), discard and purge (audited; purge deletes the bodies, and nothing when the store cannot be reached), the events switch (audited, refused for production); a caller neither staff nor an org officer is refused, and every change is `409 events_not_enabled` while the flag is off; each reply carries the keys the CLI reads |
//! | `app_events_delivery` | every event published into the org's outbox through the definer function and relayed, so its body is in the org's store and its task's `input` carries the envelope with `data: null`: an `event` task runs its listener's live build through the production executor with the envelope (read from the delivery's own records, its `data` from the org's store) as its body, `mode: "event"` and `ctx.delivery` (both reported back by the listener publishing them into the org's store), and records each attempt's outcome: `ok` acks the delivery, the run answering `delivered (HTTP n)`, and an acked one never runs again; an error, a non-2xx answer or a timeout leaves it pending with its error (capped) for the queue's retry, until the last attempt's failure kills it (and retention then leaves it); an attempt left unfinished is closed as a `crash` by the next, or by retention when the queue gave its task up or the delivery expires, and a late finish then records nothing; a thrown `NonRetryableError`, a listener whose live build stopped subscribing, a body retention deleted or a body that cannot be decoded (`1e400`) kills it at once without running the listener; an org store that cannot be reached fails the attempt as an `error` for the queue's retry, which delivers once it can, and kills the delivery on its last attempt; a listener's answer (the event's body echoed, as a 500 or a 200) is in no platform table: not the run's answer, the invocation's result, the attempt's error or any other row; a thrown error carrying the body is stored capped everywhere, the invocation row included, so the body past the cap is in no platform table; a handler's publish chains from the event (causation, root, depth, actor); a settled delivery never moves again |
//! | `app_calls` | `ctx.apps.call` through the function route: the callee runs as itself under the system identity with `ctx.caller`, answers its JSON, and records mode `call` with the caller's invocation as its parent; each refusal (undeclared, not callable, not found, not deployed, a thrown error) is a typed `AppCallError`; a chain stops at depth 8; a call to a function already on the chain (itself, or A.f -> B.g -> A.f) is refused as a `cycle` naming the chain, while A.f -> B.g -> A.h runs; under a pool of three ends `busy` within its budget and releases its permits; `ctx.apps.send` is a directed event relayed to the one callable function it names, which runs as a call with the sent body and `ctx.caller`, and one that is not callable is stored with a relay error and delivered to nobody |
//! | `app_events_retention` | a pending delivery whose task is dead or failed becomes dead with the run's error (and keeps it once the task row is gone); a pending or held delivery over 30 days old expires and its queued task is cancelled; an event over 30 days old with no pending delivery is deleted with its deliveries and attempts, one with a pending delivery is kept until that expires, and a reused key then stores a new event; a schema revision no retained event or live build uses (and recorded over an hour ago) is deleted; a sandbox's teardown deletes the events its app published there and its deliveries there, never production's or another app's, and refuses production itself; an org with `app_events` off is passed by; a sandbox's teardown deletes the org's outbox mark for its environment unless another app of the org still has that environment |
//! | `app_events_table_watch` | a function that runs on a table: one event per changed snapshot (compaction and other tables publish none), the cursor moving with the event, a raced pass publishing once, a behind-horizon or broken cursor publishing nothing until `resync`, the breaker pausing a runaway subscription, a loop write refused by the host, and the event's body in the org's store |
//! | `oltp_changes_install` | change capture installed at a production promote, in a real org store: with the org's `oltp_changes` flag off nothing is installed and no store is opened (an org with none answers at once, a missing table is not refused); a declared table gets its functions, four always-enabled triggers and a committed `oxy_changes.tables` row at version 1, and a write to it is logged without its excluded column; a missing or keyless declared table refuses the promote as the author's error, naming each, and leaves what is installed as it was; a table no longer declared loses its triggers, functions and row while its shapes and logged changes stay; installing an unchanged table again keeps its version, and a column a migration added is the next version |
//! | `oltp_changes_marks` | the change stream relay's platform half: a nudge makes a mark due; a drain that began after the margin settles it and clears its wait, one inside the margin keeps it due, waiting from that drain's start; a second lease is refused until the first expires, and the next acquisition bumps the epoch; a renewal by an expired or superseded holder fails; a hold keeps its first reason and reports only the first as new |
//! | `oltp_changes_e2e` | change capture through the real promoting publish and serve route: a table the app's migration creates is its writer's and gets four always-enabled capture triggers, and a function's `ctx.oltp` write is logged with the caller as actor, the run's invocation and a provenance MAC that verifies for that row's txid and under no other org or txid; a table the store's owner creates in the app's schema (as a workspace's `schemas/*.sql` do, granted as the migrator grants it) has its triggers attached and dropped as the owner, is captured, and a build declaring nothing removes the capture and keeps its shapes; a table a third role owns refuses the promote as the author's error naming it and its owner, with nothing installed |
//! | `oltp_changes_relay` | the change stream relay end to end, `relay_once_with` shipping into an in-memory DuckDB installed as the Airhouse sink (the tests hold one lock, the sink being the process's): an insert, update and delete through the serve route nudge the relay and ship in one pass to `oltp_<writer>.leases__changes`, typed, as `insert`/`update`/`delete` with the caller as `_actor` and each run as `_invocation_id`, the log emptied and `_progress.batch` the store's `shipped_batch`; a second pass ships nothing; a pass whose sink fails after its commit leaves the rows in the log, and the next lands each once and empties it; a transaction of five rows ships whole in one batch of a two-row limit; a row the store's owner writes ships as `unverified` with no invocation; a column a promote adds is added, null in the rows before it; a renamed column holds only its table, named in `oltp_change_holds` with its rows left in the log, while the other table ships; Airhouse's `_progress` past the store's intent ships nothing and holds the writer as a `Rewound` restore; a staging pass, and a production pass with the flag off, take no lease and ship nothing; a pass that fails after its commit backs the mark off, and the next that ships ends the backoff; transactions past the relay's ceiling together ship one batch each, and one past it alone holds its writer with nothing declared; a store where capture was never installed drains its mark; every install's baseline is shipped before the behaviour under test (`settle`); an install's baseline copies the rows already there as `platform`-signed snapshots between a begin and a complete marker in `_baselines`, and the current-state view shows them; a reshape's baseline carries a backfill its migration made, so every live row's latest change is a snapshot with the new column; a copy paused by its backlog resumes at its cursor and copies each row once; writes during a copy win over its snapshots in the view; markers a dying pass committed land once; a held table's baseline stays requested and the mark drains; two orgs whose workspaces share one Airhouse tenant ship one writer only from the org that claimed it first, the other held naming the tenant and the owner, nothing of it landing, through a resync of the owner, while one writer in two tenants ships from both |
//! | `oltp_changes_sweeps` | the change stream relay's backoff and sweeps: a failed pass backs its mark off (5 s doubling per failure to 30 min) until `retry_after`, a nudge after the failure makes it due anyway, and a pass with no failed writer ends the backoff; a backed-off mark a nudge keeps due alarms `oltp_changes_stale` once per backoff window; the weekly sweep gives a flagged org's active store a due production mark though nothing ever nudged it; a sweep publishes the relay's health gauges (oldest wait, stale, failing, held, last run), the failing and held counts only for orgs the sweep does not skip |
//! | `oltp_changes_interval` | an org's relay passes paced to `min_interval_secs`: with none, or one cleared, a mark is due as before; under 300 s a mark drained 100 s ago and nudged now is not due and one drained 301 s ago is, and the first write after an idle hour is due at once; a store nudged every sweep for ten minutes gets at most three passes while written and one redrain a margin after its last write, then settles; a wait inside the interval is not stale, nor is a due mark whose pass is still in flight a minute past its interval, while one 5 minutes past it alarms at every sweep; setting an interval makes a mark with no nudge, and clearing it keeps the nudge |
//! | `oltp_changes_staff` | the change stream's staff routes beside `resync`, behind the admin guard stack: an org Owner who is not staff is refused `interval`, `sync` and `status`; staff set and clear an org's interval (making its mark), and a value below zero or past a day is a 400 that writes nothing, the route being the only bound; `sync` nudges the mark and queues one pass whatever the interval with `oltp_changes` on, and is a 409 that nudges nothing with it off; `status` reports the mark with its interval and the app's writer's holds (not another writer's), and no backlog unless asked, on an org with no store |
//! | `app_events_table_watch_tx` | a `ctx.tx` write to the table that woke the run is refused on the statement (`EventLoop`), another table is not; a commit that wrote queues the table pass, after the commit and not before it, and a rollback queues none |
//! | `app_events_schemas` | an identical schema (whatever its key order) reuses its revision and a changed one is the next, and a reuse whose revision retention deleted under it records the schema afresh; every publish, staging included, records a revision per declared event and `live_revision` finds the one an environment's build declares; a publish whose schema is not a valid object schema is refused with the event's name |
//! | `app_environments_phase_1b` | staging hosts serve staging HTML to staff only; staging `/fn` runs for staff only; a sandbox host and a sandbox's `/fn` serve the sandbox's own build to staff only, read per request, and a name nobody created runs nothing; a cookie header and a cross-environment origin are refused; a staging task is refused by the runner |
//! | `environment_scoped_keys` | an idempotency key, a cached result or a ledger row from a non-production environment never stands in for production's |
//! | `env_schedules` | a non-production environment has function schedule rows only while its switch is on, kept to its build by its own publishes and flips; a promote leaves them; a due row fires through the tick into its environment and is not activity; the runner refuses a fire with the switch off or past expiry; the teardown retires a sandbox's rows |
//! | `env_webhooks` | `apps-env/{environment}` deliveries verify against that environment's own secret only (no fallback), are refused before queueing on a bad signature, 404 for everything unknown, and run in their environment; production's route is unchanged |
//! | `staging_functions` | a staging host runs the staging build as `ctx.channel = "staging"` for staff; the held row is written on throw and timeout; a GET carrying a body is held |
//! | `staging_write_probe` | every write `HostOp`, from a table checked against the policy, is held (Airway refused) and listed in one `app.staging.held` row, unless the policy gives it a home — an unmapped warehouse write stays held; storage, secrets and email land in their isolated staging homes |
//! | `staging_homes_differential` | the same warehouse write from staging and production lands on disjoint databases, through the real host: the mapped destination (and `ctx.tx`) vs production's; an unmapped database is held; the mapped name passes production's gate; a statement naming production's database or another is held on the mapped connection |
//! | `staging_airhouse_migrations` | staging's Airhouse migrations run in the sibling under their own ledger target, so promote still applies production's |
//! | `staging_preview_cookie_retired` | the `oxy_preview_draft` cookie is retired: its routes are gone, the production host serves the published build to staff carrying it, and the draft is served on the staging host only (`serial-db`: drives `api_router`) |
//! | `staging_publish_never_blocks` | a staging-only publish queues its sibling migration once and answers; the task's failure is its run's, never the publish's; a promote whose mapping cannot be checked still publishes with a warning; production's and the sibling's apply locks do not contend |
//! | `staging_destination_guards` | the host re-checks a staging mapping on every write against the config as it is now, failing closed: production's host and user, any mapped production database, a chain, the workspace's own Airhouse, DuckDB to DuckDB, or an unresolvable host is refused (a chain held) and nothing is written |
//! | `staging_destination_publish` | publish refuses a `nonProduction.destinations` mapping onto production's host and user (a heuristic), onto itself, onto the workspace's own Airhouse, or to an unconfigured database |
//! | `staging_function_homes` | staging `ctx.storage` works in its own silo (production's read-only behind it; `delete`/`copy` never reach production; production's key exists for `allowOverwrite: false`), `ctx.email.send` reaches the invoker alone, replies included |
//! | `staging_function_secrets` | staging `ctx.env` overlays production only for keys both the staging build and production's build mark `shared` (none for an app never promoted), `ctx.secrets.set` writes staging's path; a publish refuses `shared` on a key this build or production's writes or verifies webhooks with |
//! | `function_env_rotation` | `ctx.env` rides a per-replica cache validated by one stamp read over the app's secret rows, so a rotation or delete by a writer that runs no invalidation hook here (another replica's secrets surface, a function's own `ctx.secrets.set`) is read by the very next call |
//! | `nonprod_function_uploads` | a staging or sandbox function's `ctx.fetch` PUT to the upload URL its own invocation minted is sent, and is not in its held row; every other mutating fetch is still held — production's silo, another environment's, another app's, another host, a traversal, another bucket or query, another method, a URL an earlier invocation minted; production sends what it always sent. No V8: the real host, driven from Rust |
//! | `staging_storage_limits` | a staging silo has its own cap, and its bytes never count toward the org quota that gates production's writes |
//! | `custom_app_staging_held` | the console's held list returns a staging invoker its own `app.staging.held` rows (app and actor stamped), `[]` to another developer who may open staging, 404 to a caller who may not; production adds none; a row from before `app_id` was stamped is found by slug within the org |
//! | `secrets_audit` | a production app-secret set or delete leaves a `custom_app.secret.*` audit row naming `production`, on the staff mount and the tenant (workspace) mount alike |
//! | `secrets_promote_and_copy` | `?build=` on the staff secrets list reconciles production's keys against a named build (the promote warning), another app's build 404s; `copy_from` copies a value server-side only downhill (production → staging or a sandbox, staging → a sandbox), refused uphill, to a caller who may not open the target, and on the tenant mount; a copy is audited as `custom_app.secret.copied` |
//! | `staging_secrets_admin` | the staff secrets surface sets, lists and deletes `apps/<id>/staging/<KEY>` for staff only (oxy-authz `AppNonProduction`), audited with the environment; a key is one segment; the tenant project-secrets routes never list or reach a staging row |
//! | `staging_functions_oltp` | a staging function reads production's OLTP rows; `COMMIT`/`SET TRANSACTION READ WRITE` escapes, `set_config` (by name, `U&"…"`-escaped, or inside `query_to_xml` text) and multi-statement strings are held unsent; `READ ONLY` refuses a write inside an app-defined function |
//! | `staging_functions_oltp_branch` | with the org's OLTP staging branch, every OLTP write op (a table checked against the policy), DDL, a savepoint and an app-defined writing function run on the branch and never production; `dblink`, server files, `COPY … PROGRAM` and `ALTER ROLE` are refused there and listed in the held row; production's and staging's `ctx.oltp` resolve disjoint databases; a branch row naming production is refused |
//! | `staging_branch_migrations_races` | a branch whose table another session holds makes the queued step time out and fail its task, and the staging pointer had already moved; a file applied across a branch reset is not recorded |
//! | `staging_branch_migrations` | a publish queues the org's OLTP staging branch migration, which the executor applies under `branch:<id>` and never production's ledger or database; a failing file fails the task, not the publish; a cut and a reset copy production's ledger |
//! | `staging_migration_tasks` | (helpers) runs a publish's queued staging migration tasks through the executor production registers |
//! | `staging_functions_semantic` | a staging function reads its build's pinned model, and a rollup of the promoted model never answers it |
//! | `staging_function_pager` | a failing staging function neither pages nor claims production's first-occurrence slot, end to end (both guards: `failure_page::observe` and `claim` itself) |
//! | `decision_lever_owners` | a decision lever has one owner per environment: `claim_conflicts` names another app's build, never the app's own, and only in that environment; a staging move and production's one move onto a build claiming an owned lever are refused `decision_lever_owned` and move nothing |
//! | `decision_loader_oltp` | a decision model's loaders read the app's OLTP store and cannot write it in production: a `delete … returning` through `ctx.oltp.query` is refused and nothing is deleted |
//! | `demo_fixture` | `oxy dev seed --fixtures` builds `local/pulse-demo` through the real publish and promote: five builds, r1..r4 promoted with r4 (the bad release) live and r5 on staging, production's schedules, the audit rows, the queued runs; the history re-dated onto seven days with r4's failure rate and vitals per build; a second run is present and writes nothing; a partial fixture is rebuilt; the clear retires its schedules and leaves no row; a developer's own `pulse-demo` is never touched; r4's real `store` fails with the seeded fingerprint |
//! | `custom_app_functions_e2e` | publish, route call, isolate, invocation row; success and throw |
//! | `custom_app_functions_client_gone` | a route caller hanging up mid-run settles the row `cancelled` with no failure fingerprint, not `running` for the reaper to page as a timeout; a keyed one stays `running`, so its retry is a 409, not a second run |
//! | `custom_app_functions_diskless` | a route call on a pod with the working copy deleted answers `ctx.semantic`, `ctx.query` and `ctx.warehouse.query` from the promoted revision with the fs-leak probe at zero; an uncompiled workspace there is a retryable 503 that queues a compile, and one whose database is a file in the checkout a 503 that queues none — neither runs the isolate |
//! | `custom_app_functions_forwarded` | the same three workspaces with `OXY_IDE_UPSTREAM` naming a Factory bound in-process: the servable one runs here and the Factory sees nothing; the other two are replayed over a real hop — method, path, body and the caller's headers verbatim plus the loop guard — and the Factory's status, body and `served-by` come back under this replica's `forwarded-via`; the uncompiled one queues a compile, neither writes an invocation row. With `OXY_IDE_UPSTREAM` naming a closed port (a down Factory), the two answer the same 503s as with none configured — not the ide-down 502 |
//! | `custom_app_functions_host_failures` | a caught paging host-call failure writes its fingerprint; a caught `not_found` does not |
//! | `custom_app_functions_clickhouse` | `ctx.warehouse.insert` from the isolate onto real ClickHouse |
//! | `custom_app_functions_manual_run` | admin Run now, queue, the production driver entry point and executor, run status; its children: a check run in a named environment and every refusal around one, the invocation listings and who may read which rows (a build only staging or a sandbox serves included, and an agent's draft on an app unpublished since), the held-write and run read-backs, the logs filter |
//! | `custom_app_functions_manual_run_guards` | source scans: the executor registration and admin stack that test copies still match production |
//! | `invocation_queries` | the SQL statements a warm function call issues before its isolate starts, counted from `sqlx::query` events and bounded above |
//! | `appearance` | `user_ui_preferences`: no row is not chosen; a save is read back and replaced, and is one person's; the column refuses a fourth mode and the row goes with its person; the bundle's mode routes answer an anonymous caller 401 before reading a body |
//! | `home_preferences` | `home_user_preferences`: no row is nothing hidden and Today shown; a save is read back and replaced, never merged, and is one person's in one org; the org teams a layout's `for` reads are those of that org only |
//! | `custom_app_functions_shape_zoo` | every ClickHouse, Postgres and DuckDB zoo case, read one column at a time through `ctx.warehouse.query` in a published function, against `expect.warehouse` |
//! | `custom_app_functions_shape_zoo_oltp` | the Postgres zoo cases through `ctx.oltp` in the app's own provisioned schema, against `expect.oltp` |
//! | `custom_app_gate_revocation` | the data-plane gate re-checks membership on every call: a revoked member is refused by the next data call on the same replica, no invalidation hook in between |
//! | `shape_zoo` | `fixtures/data-shapes/zoo.json` is well formed, and the SQL built from it matches the shared vector the canary also tests |
//! | `shape_zoo_coverage` | source scans: every native type `ch_type_to_typed`, `strip_type_wrappers`, `pg_typname_to_typed`, `is_decodable` and `describe_type_to_typed` name has a zoo case, or a reasoned exemption |
//! | `sandbox_agent_token` | a sandbox agent token (`oxy_sbx_`), minted through the real route and sent to the real routers: the whole loop in a sandbox it created — introspect, create, publish, functions, a secret, a call as the app's admin, a queued check the executor admits it for again, invocations, held writes, logs, delete — with the sandbox's creator, the invocation's credential, the held row's token and one stamped audit row per write; every refusal outside that sandbox (production, staging, a sibling app of the workspace, a colleague's sandbox, another token's, a channel publish as `403 sandbox_token_refused`, a secret's value, `/admin`, the public reads, a subdomain host, `?api_key=`, a credential stored as a secret); a channel publish, a production call and a production run still refused with the route allow-list gone; the token stopping on its next request when its minter loses the grant with the grant cache still warm, is deactivated or revokes it, and a queued check cancelled; its per-token limit counting sandboxes still being torn down, and a delete decided on the row it locks; and the staging option: a token minted with `staging` publishes a draft that moves staging's pointer and leaves the app row as it was, each of the draft's guards refusing with its code (`sandbox_token_refused`, `environment_not_found`, `app_not_live`, `project_mismatch`, `publish_field_refused`), calls, checks and reads staging from its grant on, is still refused production, secrets, creating or deleting staging, promote and another app, and a token minted without it gets today's answer on every staging route; every build a token publishes, to a sandbox or as a draft, is marked (`app_builds.published_token_id`) — neither promote latest nor a rollback ships its sandbox build, a person's sandbox build ships on both once staging has served it (`staging_never_served` before), and the sandbox still serves its own marked build — no promote path ships its draft (`409 draft_published_by_agent` on promote, the admin promote, a publish token's promote, batch promote, promote latest and rollback) while a person's draft promotes as before, production never falls back to it after an unpublish, and the draft's guards are asked again under the app's row lock |
//! | `promote_rollback` | `oxyc promote` / `oxyc rollback` through the real routers: staging → production and a sandbox → staging, each pair else refused; the plan and its blockers (an unset required key, an unconfirmed schedule removal); `already_serving`, `target_moved`, `build_not_served`; rollback by default and by `to`, never a sandbox; invariant 1 on Make Live, the console rollback and promote latest, asked again under the app row lock; production migrations applied before the pointer (Make Live too) and the pointer kept on a failure; a promoting publish recording staging first, with its deprecation warning; a token-published build refused on every new path |
//! | `app_cache_fanout` | the app resolution cache fan-out on the test database: one drop `NOTIFY`d reaches two listeners once each, beside a read plane notification on the same connection; an unreadable payload arrives as `All`; a mutation's `cache::invalidate_*` call reaches every listener through the queue and the sender, and a server applying a drop announces nothing back |
//! | `custom_app_rooms` | realtime rooms over real sockets: somebody in a browser and somebody on another server (a second hub, listener and sender) meet, talk both ways and part through `NOTIFY`; another site's page, a bad name, a bad frame, an org without `app_rooms` and somebody outside the app's gate are refused |
//! | `read_plane_fanout` | the read plane's fan-out on the test database: one `NOTIFY` reaches two listeners once each; only a project whose production build declares a `readOnly` function sends one; one past the payload limit arrives as its project; a dropped connection detaches and attaches again, moving this process's epoch so an open stream says `reset`; `__oxy/fn-events` opens, tells the app its own dep tags (`all` for its whole project) and nothing of another project's, behind the app's gate; the lake sweep sends one `Scope::Lake` naming an app's tables and nothing when only the usage drain or the event log wrote |
//! | `release_timeline` | the console's release timeline: production cut into releases per build, each judged against the one before by the pure rule — red on the failure rate alone, latency and vitals amber — with its migrations, new failures and vitals per screen and build; each slow part unavailable alone; a red release serving now offers the rollback the dry-run plan names; who gets the staging and sandbox lanes |
//! | `sandbox_environments` | a sandbox resolves its own build from its row, uncached, and never another environment's; an absent or deleting one resolves to nothing; a sandbox page's data reads take the pin of its own build |
//! | `sandbox_isolation` | two sandboxes of one app, through the real serve route after a real publish: each runs its own build in its own storage silo; each reads its own secrets, then staging's, then production's `shared` ones, and cannot rotate a key it read from staging |
//! | `sandbox_isolation_airhouse` | two sandboxes' `ctx.airhouse` appends land in two distinct siblings, each on a connection scoped to its own |
//! | `sandbox_loop` | the whole loop on one app, in order: two sandboxes created by route, a build each, a call in each by `X-Oxy-App-Env`, a check through the queue and the production executor, its invocation and held list by route, a delete and its teardown — each sandbox on its own build, policy, secrets and silo, invisible to the other, to staging and to production, whose pointers never move; an upload URL one sandbox minted is sent from it and held from the other and from staging; the freed name inherits nothing. And again for the app's own database: each sandbox's `oltp_schema` goes `ready` by route, a row written in one is seen by no other environment, a teardown drops that schema alone, and the freed name starts from staging's rows |
//! | `sandbox_tail` | the live tail through the route as mounted, the real `LISTEN` connection and the follower in `run_with_runtime`: a call in a tailed sandbox reaches the stream as `start`, each line in order with its level, and `finish`, and the other sandbox's call does not; a producer sends no `NOTIFY` for a pair nobody tails; `Last-Event-ID` replays outcomes (`finish`, `replayed`), never lines; production needs the app's admin and every other environment non-production reach, a publish token is refused; an open stream's caller is asked again and a sandbox being deleted ends it; a refusal is coded JSON and `?timeout=` ends the stream with `done` |
//! | `sandbox_oltp_isolation` | with the org's OLTP staging branch, two sandboxes of one app and staging each read and write their own `orders` through the real publish, queued task and serve route, and production is untouched; a sandbox's migration adds a column only that sandbox has, under its own ledger target, and a file naming staging's schema fails the task; a statement naming another schema or changing the search path is refused and listed; before the schema is seeded, and after a branch reset until the next publish, `ctx.oltp` is refused rather than run in staging's schema; with no branch it is held as before |
//! | `sandbox_oltp_teardown` | a teardown drops that sandbox's OLTP schema and ledger rows and leaves staging's and the other sandbox's; one that cannot confirm the drop (the branch mid-reset) fails and keeps the row, then finishes once the branch is back; a state this build cannot read still gets its schema dropped; a sandbox whose row records no schema connects to nothing |
//! | `sandbox_oltp_seed` | a sandbox's schema on the org's OLTP staging branch is created by the branch owner and seeded as the app's writer: every table's structure, the rows under the cap, sequences at staging's position behind re-pointed defaults, foreign keys on the copies; the drop removes that schema alone; a name that is a writer's own schema is never created over or dropped; no branch, nothing |
//! | `env_oltp_branch` | the `custom_app_env_oltp_branch` task cuts a sandbox's own OLTP branch on a `LocalProvider` cluster: a cut with a build applies its OLTP files under `branch:<id>` and is `ready` (queued and run by the registered executor too), a cut with no build is `ready` with nothing applied, a deleted sandbox gets nothing, a failing migration leaves the branch `failed` and refused, and a migrate applies only the build the sandbox serves |
//! | `sandbox_publish` | a publish with `environment` moves that sandbox's pointer and leaves the app row, staging, production and the schedules byte-identical; a semantic pin rides the sandbox's build |
//! | `draft_publish_retention` | builds production served are kept in a retention window of their own: twelve drafts after three promotes leave every rollback target and prune the drafts' own two oldest; ten sandbox publishes after that prune nothing, and the eleventh prunes the oldest sandbox build alone |
//! | `sandbox_publish_migrations` | a sandbox publish queues its Airhouse migrations under their own kind and applies no OLTP file; the task applies nothing for a sandbox that is locked, deleted or serving another build; sandbox builds are pruned in a window of their own |
//! | `sandbox_publish_refusals` | what a sandbox publish refuses, each leaving no build row or bytes: `promote`, no reach, an unknown app or sandbox, a deleting one; a machine or app-scoped token, refused by the sandbox itself past `authorize_publish`; a sandbox deleted after admission — `409`, the stored build rolled back |
//! | `sandbox_publish_route` | the `environment` multipart field through the real publish handler: the sandbox, the two new response fields on every publish, the plain-text refusals, a publish token refused |
//! | `sandbox_routes` | create / list / show / delete through the staff console's guards: the Environment object; a duplicate, a name still tearing down, `staging` and a malformed name refused with their codes; a second `DELETE` answers the run on its way |
//! | `sandbox_outbox` | a sandbox created with `messages=capture`, through the real serve route and the console's routes: `ctx.email.send` and `ctx.notify` send nothing (SES stays silent) and are kept as `_outbox/<inverted millis>-<time>-<id>.json` in its own silo, read back by `GET …/outbox` newest first with `limit` and `has_more`; a bad limit `400 invalid_limit`, production `409 production_has_no_planes`, a missing sandbox `404`; an invoker sandbox keeps no outbox and production still sends; a capture past the silo's cap fails the way a refused storage put does and sends nothing in its place |
//! | `sandbox_outbox_instance` | a sandbox agent token reads the outbox of the sandbox instance it created and no earlier one: messages captured before the instance began are dropped before the limit, so a page is never short because of them, while a person reads them all; a token reads no outbox but its own sandbox's |
//! | `sandbox_planes_routes` | `PUT …/planes` replaces the stored object (set `{a}`, then `{b}`: the row is exactly `{b}`) and is audited; production answers `409 production_has_no_planes`, staging with no row `409 environment_has_no_row`, a bad choice `400 invalid_planes` with the row untouched; a create records `from`, `at`, `preset` and `planes` (`invalid_parent`, `invalid_fork_at`); `POST …/reset` validates, and refuses a plane with no reset `409 plane_not_resettable` |
//! | `sandbox_planes_semantic` | the `semantic` plane through those routes and the pin port: an unknown branch is `400 invalid_planes` naming it with nothing stored; a known one is stored as written (`planes_set` shows `branch:<b>`, or the object form as sent) and pinned; a non-branch choice clears a held pin and asks for no clear when there is none; a pin that fails after the store is answered with its own status and a retry pins, and one that fails after a create names the planes write that pins it; a create pins its branch, a create naming none asks the pinner nothing, and `preset: full` on an org with no OLTP database is `400 invalid_planes`; without the port a branch is `503 semantic_pin_unavailable` |
//! | `sandbox_create_from_build` | a create with `from` points the new sandbox at its parent's build (staging's, production's or a sandbox's) with a `publish` event and queues that build's migrations under the sandbox task kind; a parent with no build, and a create with no `from`, give no build and queue nothing; a sandbox agent token forks from its own sandbox (the copied build is not marked as the token's) and gets `400 invalid_parent` from staging, production and a missing parent, with no row and nothing queued |
//! | `sandbox_warehouse_overrides` | `planes.warehouse = {mode, destinations}`: stored as sent and read back by the runtime, whose policy sends a `ctx.warehouse` write to the mapped database; an override a publish would refuse (production's host and user, itself, an unknown database, a blank name, a chain, including one through a key only the build's `nonProduction.destinations` maps) is `400 invalid_planes` with the row untouched, on `PUT …/planes` and on create; the bare `"mapped"` reads no workspace, and an override in a workspace with nothing compiled is not stored |
//! | `sandbox_reset` | `POST …/reset` for `storage`, `secrets` and `messages`: each empties its own home and nothing else (a storage reset keeps the secrets, a messages reset keeps the other objects), in the order asked, stopping at the first refusal; staging's storage and secrets answer `409 plane_not_resettable` (shared by the team) while its outbox resets; a held sandbox lock is `409 environment_busy`; a deleting sandbox is not found; a sandbox agent token resets only a sandbox it created |
//! | `sandbox_routes_guards` | every handler refuses a caller without non-production reach and a publish token; the console's layers refuse a non-staff caller and answer an operator scoped to another org `404`; production mounts the routes inside those layers |
//! | `sandbox_routes_limit` | the 21st sandbox is refused and one being torn down counts; every create waits for the app row's lock, so racing creates cannot pass the limit |
//! | `sandbox_schema_collision` | a legacy `--` slug's own schema is never another app's sibling: a sandbox of that name is not created or dropped, and an apply into it — staging's or a sandbox's — fails naming the collision instead of ending "nothing to apply" |
//! | `sandbox_secrets_publish_token` | a publish token, whoever minted it, cannot list, reveal, set or delete staging's or a sandbox's secrets (the reads behind the token's own scope middleware); production's are answered as before |
//! | `sandbox_sweep` | the sweep expires a sandbox idle past its TTL (exactly what `expires_at` says) and spares one invoked since; a second replica queues nothing; a teardown stuck six hours is queued again, one still on its way is not |
//! | `sandbox_sweep_races` | the sweep looks again under the row lock: a publish that lands between its selection and its delete saves the sandbox; a retry never deletes a sandbox created again under the name |
//! | `sandbox_task_kinds` | the sandbox task kinds and the app events relay are registered with the worker fleet and filed as platform daemons in the run feed's lists (backend and frontend) and workspace health's |
//! | `sandbox_teardown` | dropping a sandbox's Airhouse sibling and ledger rows alone, never a fixed environment's; a fixed environment's is refused with everything still in it |
//! | `sandbox_teardown_failures` | a teardown whose Airhouse step cannot finish leaves the sandbox deleting: Airhouse unreachable, and a worker with no Airhouse at all while the ledger says a sibling exists; a sandbox that never had one is still torn down there |
//! | `sandbox_teardown_races` | a late teardown run removes nothing once an earlier run finished, nor anything of a sandbox created again; a run that cannot take the sandbox's lock removes nothing; a deleted app's sandbox is still torn down; a secret already gone is not a failure |
//! | `sandbox_teardown_task` | the queued teardown, through its executor, removes one sandbox's silo, secrets and row and keeps invocations, events and audit rows; a failing step leaves it deleting; a payload naming staging removes nothing |
//!
//! `custom_app_staging_pin` proves the staging semantic pin: a staging request
//! reads the draft build's pinned revision while live and every other request
//! read the promoted one, retention keeps a pinned revision, and a staging
//! revision is never promoted.
//!
//! `custom_app_functions_fixture` holds no tests: it seeds, publishes and calls.
//! `oltp_changes_fixture` holds no tests: the change stream's app, promoted and
//! written through the serve route, for `oltp_changes_e2e` and `oltp_changes_relay`.
//!
//! Most of these are database-backed via [`common::test_db`], which gives each
//! test its own database cloned from a per-run template. The binary is therefore
//! in the `db-per-test` group (`max-threads = 4`) in `.config/nextest.toml`, not
//! the fully-serialized `serial-db` group — they contend for one Postgres server,
//! not for a schema.

#[path = "../../../../tooling/test-utils/harness/mod.rs"]
mod common;
#[path = "../../../../tooling/test-utils/harness/durable_run_queue.rs"]
mod durable_run_queue;
#[path = "../../../../tooling/test-utils/harness/oltp_fx.rs"]
mod oltp_fx;

mod admin_app_workspace_in_org;
mod airhouse_overlay;
mod app_cache_fanout;
mod app_calls;
mod app_environments;
mod app_environments_phase_1b;
mod app_events_api;
mod app_events_branches;
mod app_events_delivery;
mod app_events_gate;
mod app_events_outbox;
mod app_events_publish;
mod app_events_relay;
mod app_events_retention;
mod app_events_subscriptions;
mod app_events_table_watch;
mod app_events_table_watch_tx;
mod app_events_tables;
mod app_role_memo;
mod app_scoped_secrets;
mod appearance;
mod catalog_console;
mod catalog_default_installs;
mod catalog_install_functions;
mod catalog_install_store;
mod catalog_installs;
mod custom_app_access_control;
mod custom_app_activity_roles;
mod custom_app_deletion;
mod custom_app_functions_clickhouse;
mod custom_app_functions_client_gone;
mod custom_app_functions_device;
mod custom_app_functions_diskless;
mod custom_app_functions_e2e;
#[path = "../../../../tooling/test-utils/harness/custom_apps/custom_app_functions_fixture.rs"]
// `usage_sink` is `oxy-server`'s group's since the functions-only modules
// that used it here left with the functions surface (custom-apps split C8).
#[allow(dead_code)]
mod custom_app_functions_fixture;
mod custom_app_functions_forwarded;
mod custom_app_functions_host_failures;
mod custom_app_functions_manual_run;
mod custom_app_functions_manual_run_guards;
mod custom_app_functions_oltp_reuse;
mod custom_app_functions_semantic_revision;
mod custom_app_functions_shape_zoo;
mod custom_app_functions_shape_zoo_oltp;
mod custom_app_gate_revocation;
mod custom_app_live_build;
mod custom_app_platform_runtime;
mod custom_app_rooms;
// Shared with `oxy-server`'s group, where the cases that drive the agent
// piece's handlers went in domain CA3 (`oxy-api-custom-apps-agent`: a surface
// may not depend on another, not even for tests).
#[path = "../../../../tooling/test-utils/harness/custom_apps/custom_app_procedure_run_fixture.rs"]
#[allow(dead_code)]
mod custom_app_procedure_run_fixture;
mod custom_app_staging_held;
mod custom_app_staging_pin;
mod custom_app_storage_routes;
mod custom_app_usage_airhouse_reads;
mod custom_app_visibility;
mod custom_apps_cache_invalidation;
mod custom_apps_publish_function_artifacts;
mod custom_apps_publish_machine;
mod custom_domains;
mod decision_loader_oltp;
mod demo_fixture;
mod demo_llm_usage;
mod draft_publish_retention;
mod env_oltp_branch;
mod env_schedules;
mod env_webhooks;
mod environment_scoped_keys;
mod example_app_serving;
mod function_access_gate;
mod function_env_rotation;
mod function_failure_alerts;
mod function_read_plane_host;
mod functions_access_admin;
mod home_preferences;
mod insights_ai_asking;
mod invocation_queries;
mod kill_switches;
mod llm_usage_admin;
mod mail_in;
mod mail_in_hardening;
mod mail_page;
mod mail_page_limits;
mod mail_senders;
mod me_apps;
mod nonprod_function_uploads;
mod oltp_changes_e2e;
#[path = "../../../../tooling/test-utils/harness/custom_apps/oltp_changes_fixture.rs"]
mod oltp_changes_fixture;
mod oltp_changes_install;
mod oltp_changes_interval;
mod oltp_changes_marks;
mod oltp_changes_relay;
mod oltp_changes_staff;
mod oltp_changes_sweeps;
mod preview_read_only_session;
// The promote checks' own cases (`app_checker`, `build_checks`,
// `promote_checks_production`) went to `oxy-server`'s group in domain CA3:
// they drive `oxy-api-custom-apps-build-checks`, which this crate may not
// name. What they share with the cases here is this fixture, which both
// groups include.
#[path = "../../../../tooling/test-utils/harness/custom_apps/promote_checks_fixture.rs"]
#[allow(dead_code)]
mod promote_checks_fixture;
mod promote_checks_gate;
mod promote_rollback;
mod public_routes;
mod publish_attempts;
mod publish_audit;
mod read_plane;
mod read_plane_fanout;
mod release_timeline;
mod sandbox_agent_token;
mod sandbox_create_from_build;
mod sandbox_environments;
mod sandbox_isolation;
mod sandbox_isolation_airhouse;
mod sandbox_loop;
mod sandbox_oltp_isolation;
mod sandbox_oltp_seed;
mod sandbox_oltp_teardown;
mod sandbox_outbox;
mod sandbox_outbox_instance;
mod sandbox_planes_routes;
mod sandbox_planes_semantic;
mod sandbox_publish;
mod sandbox_publish_migrations;
mod sandbox_publish_refusals;
mod sandbox_publish_route;
mod sandbox_reset;
mod sandbox_routes;
mod sandbox_routes_guards;
mod sandbox_routes_limit;
mod sandbox_schema_collision;
mod sandbox_secrets_publish_token;
mod sandbox_sweep;
mod sandbox_sweep_races;
mod sandbox_tail;
mod sandbox_task_kinds;
mod sandbox_teardown;
mod sandbox_teardown_failures;
mod sandbox_teardown_races;
mod sandbox_teardown_task;
mod sandbox_warehouse_overrides;
mod secrets_audit;
mod secrets_promote_and_copy;
mod seed_example_app;
// The custom-app Sentry surface tag the real gate sets
// (`custom_apps_gates::check_custom_app_gates`): in-process, no database. Up
// from `oxy-workspace-runtime`'s group with the gate (depth stage C, A2).
mod sentry_surface_gate;
mod shape_zoo;
mod shape_zoo_coverage;
// Shared with `oxy-server`'s `custom_app_ask_recovery` (depth E6, 5/5) and,
// since domain CA3, the agent piece's staging cases there.
#[path = "../../../../tooling/test-utils/harness/custom_apps/staging_agent_ask_fixture.rs"]
#[allow(dead_code)]
mod staging_agent_ask_fixture;
mod staging_airhouse_migrations;
mod staging_branch_migrations;
mod staging_branch_migrations_races;
mod staging_destination_guards;
mod staging_destination_publish;
mod staging_function_homes;
mod staging_function_pager;
mod staging_function_secrets;
mod staging_functions;
mod staging_functions_oltp;
mod staging_functions_oltp_branch;
mod staging_functions_semantic;
mod staging_homes_differential;
#[path = "../../../../tooling/test-utils/harness/custom_apps/staging_homes_fixture.rs"]
mod staging_homes_fixture;
mod staging_migration_tasks;
mod staging_preview_cookie_retired;
mod staging_publish_never_blocks;
mod staging_secrets_admin;
mod staging_storage_limits;
mod staging_write_probe;
mod storage_history_query;
mod warehouse_writes_on_engines;

// The publish entry points over the seam's publisher (domain CA3).
mod publishing;

#[path = "../../../../tooling/test-utils/harness/no_compiles.rs"]
mod no_compiles;
#[path = "../../../../tooling/test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
#[path = "../../../../tooling/test-utils/harness/open_llm_gate.rs"]
mod open_llm_gate;
#[path = "../../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;

/// The durable task queue, the kernel `TaskQueue` port's one adapter: what the
/// tests hand the functions that enqueue, as `oxy-server` hands its
/// `runtime_host::task_queue()` (ac1f-5).
pub(crate) const QUEUE: &oxy_airconductor::task_queue::DurableTaskQueue =
    &oxy_airconductor::task_queue::DurableTaskQueue;

/// `db` and [`QUEUE`], as a sandbox's create, delete and sweep take them.
pub(crate) fn env_on(
    db: &sea_orm::DatabaseConnection,
) -> oxy_server::custom_apps_environments_door::custom_apps_sandboxes::ops::OnQueue<'_> {
    oxy_server::custom_apps_environments_door::custom_apps_sandboxes::ops::OnQueue {
        db,
        queue: QUEUE,
    }
}

use oxy_server::custom_apps_environments_door::custom_apps_sandboxes::{
    SandboxError, TeardownReason, branch::NewBranch, ops as sandbox_ops,
};

/// `ops::create` over [`env_on`]: one call where a test creates a sandbox.
pub(crate) async fn sandbox_create(
    db: &sea_orm::DatabaseConnection,
    app: &entity::apps::Model,
    environment: &oxy_surface_core::custom_app_environment::AppEnvironment,
    owner: &oxy_surface_core::audit::RequestActor,
) -> Result<entity::app_environments::Model, SandboxError> {
    sandbox_ops::create(env_on(db), app, environment, owner).await
}

/// `ops::create_with` over [`env_on`].
pub(crate) async fn sandbox_create_with(
    db: &sea_orm::DatabaseConnection,
    app: &entity::apps::Model,
    environment: &oxy_surface_core::custom_app_environment::AppEnvironment,
    owner: &oxy_surface_core::audit::RequestActor,
    branch: NewBranch,
) -> Result<entity::app_environments::Model, SandboxError> {
    sandbox_ops::create_with(env_on(db), app, environment, owner, branch).await
}

/// `ops::begin_delete` over [`env_on`].
pub(crate) async fn sandbox_begin_delete(
    db: &sea_orm::DatabaseConnection,
    app: &entity::apps::Model,
    environment: &oxy_surface_core::custom_app_environment::AppEnvironment,
    actor: Option<&oxy_surface_core::audit::RequestActor>,
    reason: TeardownReason,
) -> Result<String, SandboxError> {
    sandbox_ops::begin_delete(env_on(db), app, environment, actor, reason).await
}

/// `ops::delete` over [`env_on`].
pub(crate) async fn sandbox_delete(
    db: &sea_orm::DatabaseConnection,
    app: &entity::apps::Model,
    environment: &oxy_surface_core::custom_app_environment::AppEnvironment,
    actor: Option<&oxy_surface_core::audit::RequestActor>,
    reason: TeardownReason,
) -> Result<sandbox_ops::Deletion, SandboxError> {
    sandbox_ops::delete(env_on(db), app, environment, actor, reason).await
}

/// `oxy-api-custom-apps`' state (domain S1), built from a bare `AppState` by
/// the door the mount builds it through.
pub(crate) fn custom_apps_state() -> oxy_api_custom_apps::CustomAppsState {
    oxy_server::custom_apps_state(&oxy_server::router::bare_app_state())
}

/// `oxy-api-custom-apps-launcher`'s state (custom-apps split C11a), built from
/// a bare `AppState` by the door the mount builds it through.
pub(crate) fn launcher_state() -> oxy_server::custom_apps_launcher_door::LauncherState {
    oxy_server::custom_apps_launcher_state(&oxy_server::router::bare_app_state())
}

/// `oxy-api-custom-apps-operate`'s state (custom-apps split C11b), built from a
/// bare `AppState` by the door the mount builds it through.
pub(crate) fn operate_state() -> oxy_server::custom_apps_operate_door::OperateState {
    oxy_server::custom_apps_operate_state(&oxy_server::router::bare_app_state())
}

/// The publisher `oxy-server`'s seam builds (domain CA3), for the tests that
/// drive a publish, a promote, a secret write or a teardown directly.
pub(crate) fn publisher() -> oxy_custom_apps::publisher::Publisher {
    oxy_server::custom_apps_publisher()
}

/// The publisher's OLTP port (`oxy-server`'s `OltpStoreInstalls`), for the
/// catalog-install tests that migrate an install's store directly.
pub(crate) fn oltp() -> &'static dyn oxy_custom_apps::publisher::OltpInstalls {
    static OLTP: std::sync::LazyLock<std::sync::Arc<dyn oxy_custom_apps::publisher::OltpInstalls>> =
        std::sync::LazyLock::new(|| publisher().oltp);
    &**OLTP
}

/// The demo seed's moves through the publish saga that `oxy-server`'s seam
/// builds (`SeedMoves`, custom-apps split C10a), for the demo-fixture tests
/// that seed directly.
pub(crate) fn seed_moves() -> std::sync::Arc<dyn oxy_server::custom_apps_seed_door::SeedMoves> {
    oxy_server::custom_apps_seed_moves()
}

/// The serve route's required state and the data-plane query executor the
/// tests mount. In `custom_app_functions_fixture`, which has no tests of its
/// own, so `oxy-server`'s group can include it (depth E6, 5/5).
pub(crate) use custom_app_functions_fixture::{
    function_hosts, function_relay, host_ports, query_executor, serve_state, token_audit,
};

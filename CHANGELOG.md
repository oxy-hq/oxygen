# Changelog

All notable changes to this project will be documented in this file.

## [0.5.166] - 2026-12-24

### 🚀 Features

- Airway-only worker pool, and a dedicated mode that keeps airway off every other node (#5427)
- Airway runner subcommand and frame wire (loopback) (#5431)
- Airway runs in an agent sandbox behind airway_sandbox (#5433)
- Isolation PublicAnd intent, public+airhouse profile, and a model-proxy template that allows one ip:port (#5429)
- Isolated agent task runs the claude cli through a model proxy with no key in the guest (#5428)
- Isolation port gets a Bedrock AgentCore Code Interpreter backend (trial) (#5430)
- Custom apps, a queued run trigger task for app function tasks (b1 pr 1) (#5436)
- Custom apps, ctx.tasks.enqueue for app function tasks (b1 pr 2) (#5438)
- Custom apps, cap app tasks at 16 live and 8 per invocation, delay task-run enqueues by 5 s (#5439)
- Airdynamic storage, postgres ledger and airhouse store behind the engine's ports (#5440)
- Admin sandboxes page and isolation metrics for refused acquires and provider refusals (#5446)
- Isolated agent runs wait for a sandbox instead of failing, and isolation scaling metrics (#5449)
- Internal jobs operator control plane with task history, pause, worker registry and queue scaling fixes (#5450)
- Custom apps read the caller's positions, limit a function to app admins, and try a call as a member (#5453)
- Custom apps staff see every failing function and can pause one function or schedule (#5451)
- Staff can see who holds what access, why, and until when (#5452)
- Staff console: a Roles page on each org shows who holds what across its apps (#5455)
- Isolated airway runs wait for a sandbox, and an org can hold at most a set number of sandboxes (#5463)
- Queue lanes with a fleet-wide limit per lane and per workspace, set from the internal jobs console (#5454)
- Airhouse console rotates a service account and repairs a tenant, broker mints once per key (#5462)
- Org settings: a Roles page shows owners and admins who holds what across their apps (#5464)
- Airdynamic scores worlds on schedule and reads back through routes (#5448)
- Airhouse console cancels a running statement, shows the deletion backlog, pool and broker export metrics (#5470)
- Airhouse console shows and edits a tenant's query limits (#5472)
- Web-app settings is nine pages in three groups, merged pages keep each part's gate (#5476)
- Queue tasks get an execution limit per attempt, three more kinds retry per their policy (#5484)
- Airhouse console shows statement cost and progress, and switches a tenant's diagnosis logs (#5479)
- Ctx.llm.complete reads a stored pdf or picture by storage key (#5488)
- Airdynamic takes forecasts from oxygen's producers through a queued record command (#5482)
- Airconductor pause scope app, an app environment's queued runs held by not selecting them (b2 pr 2a) (#5478)
- Queue selection and lease read a run's concurrency group (#5480)
- Ctx.tasks.hold, release and held (b2 pr 2b) (#5481)
- Staff copy a workspace secret to another workspace on the server, and oxyc secrets copy (#5496)
- App functions name a concurrency group, and both writers stamp it (#5483)
- Anomaly monitors and decision runs record their forecasts into airdynamic worlds (#5498)
- An operator's function pause holds the function's queued runs instead of failing them (b2 pr 2c) (#5499)
- Mail in, an email address per custom app that starts a function (#5505)
- Mail in reads real mail from the receiving queue (#5506)
- *(custom-apps)* The app and org pauses hold queued runs, with a discard on lift (#5504)
- Airdynamic module worlds run their typescript through v8 (#5508)
- Custom apps held mail gets a console page and senders can be allowed there (#5511)
- Airdynamic builds publish to staging, pass a replay gate and promote to production (#5512)
- The airdynamic store_sales pilot: template, monitor backfill, report and runbook (#5513)
- Mail in is safe to leave on: limits, retries, one run per message, risky files refused, deletion (#5524)
- The mail page lists, opens, releases and runs again every message an app received (#5525)
- One mail address per customer, and files that go with an app call (#5527)
- Airhouse settings give a DuckDB client its attach statement, over airhouse's quack endpoint (#5491)
- Airhouse console pauses, resumes and moves up a tenant's maintenance (#5539)
- Agentic every analytics run uses react, and agents it can't serve say why (#5558)

### 🐛 Bug Fixes

- Isolated agent cli runs its tools without asking, the run read shows its report, and a provider refusal is logged (#5442)
- Admin cost panel counts sandbox and custom-app llm spend (#5441)
- Isolation probe read shows the executor's report, as the agent read does (#5444)
- The demo seed re-dates its anomalies without colliding with its own rows (#5458)
- An isolated exec on a node that just joined waits for its kubelet instead of failing (#5457)
- Custom apps a server's own cache drop counts as an echo, and one failure reads as one failure (#5465)
- An isolated claim waits 90 s for a cold sandbox, not 60 (#5467)
- Agentic analytics duckdb binder-error tests compile and run in ci (#5468)
- Llm one-shot calls cache the system prompt only, not the per-call message (#5456)
- Llm single-message helpers cache the system prompt only, not the per-call message (#5474)
- Lane limit changes fill the audit log's before and after columns (#5477)
- One-shot queue tasks stop when cancelled, eleven more kinds observe their token (#5486)
- Sdk testing storage fake returns and requires full silo keys (#5490)
- Ctx.llm.complete labels a refused storage key as a bad request (#5492)
- Session insights counts, heatmaps, forms, masking and console after the first production day (#5418)
- Serve boots when kubernetes injects a service variable named like the model proxy port (#5497)
- Three dead ends a new custom app hits (stale manifest warnings, missing oltp writer, openai schema) (#5500)
- Decision input bootstrap wraps round the history and keeps the hour of day (de-18) (#5502)
- Preagg leftover sweep lists names from the catalog a page at a time and drops a batch in one transaction (#5509)
- Tenancy reserves the org slug in, the production mail-in domain (#5510)
- Airhouse console pod card lays out by its own width, so the chart no longer covers the meters (#5514)
- Airhouse credential revoke accepts the usernames airhouse mints, not hex only (#5515)
- The worker logs what kind of task it took, not what the task was given (#5526)
- Sdk strip-to-select swap no longer loops when the strip shares its row (#5494)
- Tenancy admin delete answers 409 for a RESTRICT violation on PostgreSQL 18 (#5557)
- A file handed from one app to another keeps its original name (#5550)

### 💼 Other

- Drop the rolldown-plugin-dts override so the sdk builds on typescript 7.1 (#5556)

### 🚜 Refactor

- Agentic llm and analytics solver tests split into topic modules (#5466)
- Agentic deletes the old chat analytics engine (#5559)

### 📚 Documentation

- The isolated agent guest runs as uid 65532, not 1000 (#5443)
- App function tasks design, an app queues its own function on airconductor (#5435)
- Airdynamic phase 1a plan 3, storage adapters and the surface (#5437)
- Refresh ownership matrix + CODEOWNERS (weekly) (#5361)
- Llm cost doc re-checks bedrock for the product and corrects the cache-point claim (#5460)
- Airdynamic phase 1a plan 4, oxygen's producers record through a queued command (#5471)
- App task groups design, b2 moves an app's job queue features onto airconductor (#5473)
- Crabbox skill drops the interim 4-box rule now that ferret's usage check is deployed (#5493)
- Airdynamic phase-1a plan 5, the customer r pilot (#5501)
- Mail in reader's list permission is on the bucket, with no prefix condition (#5507)
- A cli skill for the features built on the semantic model (#5520)

### ⚡ Performance

- Decision step loop reuses its buffers and keeps delay lines in a ring (de-20) (#5503)

### 🧪 Testing

- Airway wire round trip never generates a null snapshot schema (#5447)

### ⚙️ Miscellaneous Tasks

- Main requires one check, ci passed, and the merge train is removed (#5434)
- Sdk 2.39.0 (#5445)
- Crabbox up.sh drops the box caps for a ferret incident, rjust and the skill pick the box size by job (#5485)
- Bump pnpm to 12.30.1 (#5542)
- Bump cargo-nextest to 0.9.154 (#5548)
- Bump trivy to 0.77.0 (#5549)
- Bump the video poc edge gateway to nginx 1.30 (#5555)
- Bump the gh cli used by the nightly cleanup to 2.108.0 (#5552)
- Bump k6 to 2.4.0 (#5551)
- Bump ast-grep for the claude search tools action to 0.51.4 (#5554)
- Bump knip in the monthly dead code cleanup to 6.58.0 (#5553)
- Pin the prebuilt runtime image to debian trixie (#5546)
- Refresh the debian trixie digest of the sandbox runner (#5544)
- Bump claude code in the sandbox runner to 2.1.352 (#5543)
- Bump cosign in the edge image to 3.1.7 so it can verify our signatures (#5541)
- Bump mold to 3.1.0 (#5547)

## [0.5.165] - 2026-12-17

### 🚀 Features

- Sdk shell brings back ask oxygen behind the per-org app_shell_ask flag (#5246)
- Just reap cleans up dev servers, containers and worktrees finished agent sessions left behind (#5305)
- Ctx.llm.complete, a model call for app functions, with a usage record and an admin pause (#5318)
- Llm call gate, one port every model call passes, with ctx.llm.complete and the world-model proxy behind it (#5321)
- Dev seed model calls for the example apps, with a manifest line and tests (#5352)
- Scalability reference doc and the bounds it found missing: streams, migrations, retention (#5345)
- Postgres sessions name their process, the system architecture pages and a reference-architecture review (#5346)
- Custom-app session insights: replay, heatmaps, live view, ai notes and surveys (#4705)
- Kill switches for an org's functions, webhook intake and model calls (#5369)
- Kill switches for one app's functions and agent runs' model calls (#5371)
- Outbound http gets a circuit breaker per host (#5373)
- An oxy function that spins is stopped on its cpu time, not its wall-clock timeout (#5374)
- A bound frontline device syncs on its own with a short-lived device token (#5358)
- Airdynamic engine crates for scoring, detectors, support and boundary types (#5280)
- Secrets read values bound to their tenant and name (#5378)
- A device token is minted only by a device that proves it holds its enrolled key (#5379)
- Secrets write values bound to their tenant and name (#5383)
- Airhouse, oltp and camera ciphertexts read values bound to their row (#5388)
- Queue enqueue takes an optional dedupe key, so a retried enqueue joins the live task (#5390)
- A weekly report names the control-plane postgres statements over the 100 ms budget (#5389)
- Airhouse, oltp and camera secrets are written bound to their row (#5393)
- Oxy reseal-secrets binds every stored secret to its row (#5396)
- Crabbox from claude code cloud sessions, cloud-session.sh and cloud-env.sh (#5391)
- Notifications inbox keeps 30 days, with its sends and content (#5404)
- Metric anomaly retention sweeps closed insights after 90 days, whole events with their ledger rows (#5407)
- Review proof runs, a prove tool for the verifier behind REVIEW_PROOF off, observe and promote (#5370)
- A device call reads its own store's roster through ctx.org (#5363)
- Oxy functions run in a sandboxed child process behind the fn_sandbox flag (#5411)
- Crabbox setup.sh sets up a laptop, checking each service is reachable and finding the aws profile by account (#5414)
- Airdynamic engine lifecycle, writers, observation, scoring and run_world (phase 1a plan 2) (#5405)
- Isolation port, local and kubernetes backends, and a flagged staff probe as its first caller (#5422)

### 🐛 Bug Fixes

- Decision lost runs close after the queue purges their task, on series and comparison reads, and by a sweep (#5234)
- Web-app home drops the project-setup-incomplete toast (#5239)
- Decision run writes are fenced on the queue claim, so a stale attempt cannot mix its snapshot into a re-claim (#5237)
- Decision runs read the compiled spec leniently, so a key a newer binary added no longer fails every run (#5253)
- Decision sdk types match the run the server sends, held by a rust-to-ts contract test (#5251)
- Agentic test judge fails closed with a reason when the anthropic api call throws, after one retry (#5302)
- Crabbox setup fails and repairs a half-installed node and pnpm (#5319)
- Custom-app query routes answer a warehouse at capacity with a retryable 503, not a 400 (#5354)
- Duckdb read-only scanner refuses a token that does not advance, so a runaway mutant fails, not OOMs (#5355)
- Decision per-entity search reports the chosen vector simulated, with the gap to its additive prediction (de-19) (#5313)
- Shared locks survive a panic, and worker readiness follows postgres (#5367)
- Frontline kiosks can be re-enrolled in place, so a reinstalled till keeps its device (#5357)
- Outbound http clients always carry a deadline (#5372)
- Llm turn thinking off for no-tools model calls on Claude 5 models (ThinkingConfig::Off) (#5381)
- Outbound http moves 69 bare sends onto the per-host circuit breaker (#5387)
- Github webhook acts on a redelivered push once per delivery id (#5394)
- Outbound breaker keys toast and omni calls per workspace (#5395)
- Long advisory-lock holds open no idle transaction, so session timeouts can go on (#5400)
- Crabbox up.sh and down.sh refuse stray arguments and print help instead of acting on them (#5368)
- Preview schema's first create claims its row and holds no transaction across create schema (#5402)
- Region settings fail closed instead of defaulting to another region (neon oltp, camera clips) (#5401)
- Preview ttl drop holds no transaction across its airhouse ddl (#5408)
- Review proof image links with mold, as ci does, so oxy-server's arm64 test binary links (#5410)
- Crabbox prints the box's ip, not its tailnet name (#5412)
- Airway refuses source paths read with server credentials outside the workspace zone (#5416)
- Airway refuses source hosts on private or internal addresses (#5417)
- Isolation env reads go through the boot config, restoring main's env guards after #5422 (#5423)
- Airway engine enforces the source egress allow-list at connect time (#5424)
- Isolation put_file stops truncating over kubernetes exec, and short-idle claims survive the wait for a pod (#5425)

### 💼 Other

- Deno_core 0.414 (v8 158) for the v8 patch window (#5398)
- Pnpm 12.29.0 across the repo, its lockfiles, ci setup and scaffold templates (#5403)

### 🚜 Refactor

- Notifications contracts, the vocabulary moves to oxy-notifications-contracts (#5247)
- Notifications contracts, ctx.notify goes through the AppNotifications driver port (#5250)
- Notifications contracts, platform notices go through a PlatformNotices port (#5249)
- Custom-apps split C8, functions becomes its own surface crate (#5221)
- Callers import orchestrator vocabulary from agentic-core (ac1f-4) (#5255)
- Notifications contracts, the console test is api-notifications' and custom-apps names only the contracts (#5256)
- Agentic-pipeline enqueues and reads through the taskqueue port (ac1f-5) (#5258)
- Oxy-api-tenancy no longer depends on oxy-workspace-health, partner health goes through a port (domain backlog) (#5257)
- Oxy-api-world-model no longer depends on oxy-cameras, the camera bridge moves to oxy-server (domain backlog) (#5259)
- Oxy-api-slack no longer depends on agentic-analytics, event vocabulary to agentic-core (domain backlog) (#5260)
- Agentic-http reads the queue through runtime SQL outside the orchestrator (ac1f-5) (#5261)
- Oxy-api-metric-monitoring no longer depends on agentic-analytics, anomaly_period moved (domain backlog) (#5262)
- Oxy-api-observability no longer depends on oxy-usage-report, llm_usage moved to the kernel (domain backlog) (#5263)
- Oxy-api-notifications no longer depends on oxy-metric-monitoring, severity_rank moved (domain backlog) (#5264)
- Workspace-health, eval and decision enqueue through an injected taskqueue port (ac1f-5) (#5265)
- Create oxy-custom-apps-contracts; api-observability names no custom-apps core (domain backlog) (#5266)
- Api-admin and api-documents take their s3 client from oxy-platform, not oxy-custom-apps (domain backlog) (#5267)
- World-model reaches the custom-app gate through its own customappboundaries port (domain backlog) (#5269)
- Global ticks, experiments and preview drops enqueue through queue ports (ac1f-5) (#5268)
- Oxy-api-workspace-health no longer depends on agentic-analytics, MetricTreeRunner from owner (domain backlog) (#5272)
- Oxy-api-previews no longer depends on agentic-automation, is_scoped from agentic-core (domain backlog) (#5276)
- Oxy-api-custom-apps-functions no longer depends on oxy-usage-report, Period to the kernel (domain backlog) (#5271)
- Billing reads custom-app usage through the AppUsageReports port (domain backlog) (#5270)
- Workspace-config reaches app secret hooks through the ProjectSecretHooks port (domain backlog) (#5274)
- Custom-app cache invalidation port; tenancy, frontline, workspaces name no custom-apps core (domain backlog) (#5273)
- Oxy-api-custom-apps no longer depends on agentic-airway, the airway spec to oxy-config (domain backlog) (#5277)
- Oxy-api-custom-apps-agent no longer depends on agentic-automation, AutomationConfig moved (domain backlog) (#5278)
- Custom-apps surfaces enqueue through injected queue ports (ac1f-5) (#5279)
- Oxy-api-experiment reaches metric monitoring through its own ports (domain backlog) (#5281)
- Compile-runtime enqueues through an injected taskqueue port (ac1f-5) (#5284)
- Create oxy-slack-contracts; api-notifications and api-metric-monitoring name no slack core (domain backlog) (#5283)
- Notification delivery schedules the quiet-hours summary through a taskdeps queue (ac1f-5) (#5282)
- The previews compile console and preview retire go through queue ports (ac1f-5) (#5285)
- Custom-apps functions read sandbox companies through their own port, not oxy-previews (domain backlog) (#5287)
- Airway offline change check moves into agentic-airway, sharing its connector build with preview_scan (pv-c 1) (#5288)
- Notifications and identity read live builds through the custom-apps livebuilds port (domain backlog) (#5286)
- Custom-apps agent queues preview runs through its own port, not oxy-previews (domain backlog) (#5289)
- Api-previews checks airway changes through AirwayRuns::check_change, mirrored types (pv-c 2) (#5290)
- Custom-apps split C11c, the demo seed becomes oxy-custom-apps-seed (#5295)
- Api-previews plans airway samples through AirwayRuns::plan_sample, mirrored types (pv-c 3) (#5291)
- Custom-apps path guards and mutants scope hold across the phase-d folder move (d0) (#5294)
- Slack crates move into crates/slack/{contracts,core,api} (phase d) (#5297)
- Api-previews compares samples through AirwayRuns::compare_sample; no agentic-airway dep (pv-c 4) (#5292)
- Agentic-runtime names core vocabulary at its agentic-core paths, not the orchestrator facade (ac1 p0) (#5293)
- Api-notifications moves into crates/notifications/api (phase d) (#5298)
- Durablerunqueue enqueues through the injected taskqueue port, not the queue's crud (ac1 p1) (#5296)
- Custom-apps split C11 prep, the AppVerdicts port and the launcher/operate edges cut (#5299)
- Custom-apps split C11a, the launcher reads become oxy-api-custom-apps-launcher (#5300)
- Decision crates move into crates/decision/{wire,core,api} (phase d) (#5303)
- One kernel OrgSecretStore port, implemented once in oxy-platform (#5304)
- Agent surface reads and ends preview runs through its EnvironmentPreviewRuns port (#5306)
- The task queue leaves agentic-runtime for oxy-airconductor, a t1 infrastructure crate (ac1 pr 1) (#5307)
- Platform_facts read model moves into oxy-custom-apps (funcs split f0b) (#5309)
- Custom-apps split C11b, read-backs, Run now, data browser and logs become oxy-api-custom-apps-operate (#5301)
- The worker and coordinator leave agentic-runtime for oxy-airconductor-worker, a t1 crate (ac1 pr 2) (#5312)
- Custom-apps cores move into crates/custom-apps/{contracts,core,core-data,core-runtime} (phase d, d-ca1) (#5314)
- Functions crate names its imports and owners, small pieces sink (funcs split f0) (#5310)
- Airconductor cleanup, oversized files split, kernel shims dropped, tests back to their crates (ac1 pr 3) (#5315)
- The function ABI sinks into oxy-custom-apps-runtime (funcs split f1) (#5316)
- Ctx.apps.call asks an AppCalls port the surface answers (funcs split f2) (#5317)
- Function hosts are built through a FunctionHostFactory port (funcs split f3) (#5323)
- Function runs reach the v8 runtime through an IsolateEngine port, call trace sinks (funcs split f3b) (#5325)
- The v8 isolates leave oxy-api-custom-apps-functions for oxy-custom-apps-isolate, a t2 crate (funcs split f4) (#5327)
- The function host leaves oxy-api-custom-apps-functions for oxy-custom-apps-host, a t2 crate (funcs split f5) (#5326)
- Custom-apps surfaces and seed move into crates/custom-apps/ (phase d, d-ca2) (#5328)
- Oxy-api-custom-apps-functions moves into crates/custom-apps/api-functions (phase d, d-ca2b) (#5329)
- Thirteen domains move into crates/<domain>/{core,api} folders (phase d, w1) (#5330)
- Authn joins crates/identity, access gets crates/access/{core,api} (phase d, w2) (#5331)
- Preagg and api-semantic move into crates/semantic-model/{core,api} (phase d, w3a) (#5332)
- Agentic api surfaces move into crates/agentic/*-api (phase d, w3b) (#5333)
- The t0 kernel crates move into crates/kernel/ (phase d, w4a) (#5334)
- Infrastructure crates move into crates/infrastructure/ (phase d, w4b) (#5335)
- Composition crates join crates/composition, guards and test-utils join crates/tooling (phase d, w4c) (#5336)
- Agentic-http and agentic-pipeline drop re-exports of runtime and llm items (#5339)
- Oltp migrator splits mentions_concurrently into a small lexer (#5340)
- Preagg cycle splits run_preagg_task into named steps (#5341)
- Analytics extract_table_column_refs splits into head, column and step readers (#5342)
- Duckdb connector read-only scanner and value conversion split into small tested pieces (#5344)
- Airhouse import splits load_with and read_file into named steps (#5343)

### 📚 Documentation

- Document and email intake as a platform feature, design and roadmap line (#5311)
- Airconductor workload design, lanes, sync waits, executor api and claim-time fairness (ac2) (#5324)
- Airdynamic design, a layered trust layer that scores every model's predictions (#5004)
- Propose edge authorization for store devices that decide offline (#5360)
- Env example cpu limit line order (#5376)
- Airdynamic phase 1a plan 1, the engine's maths and wire crates (#5275)
- Airdynamic phase 1a plan 2, the engine's lifecycle over in-memory ports (#5380)
- Fleet docs match production for the factory, function placement, max_connections and zones (#5384)
- Llm thinking off-switch docs name ThinkingConfig::Off; agentic-llm doc links resolve (#5385)
- V8 patch cadence says the js-engine-eval experiment still pins deno_core 0.413 (#5399)
- Design for running oxy functions outside the serve process (#5406)
- Review doc's table-growth row matches the retention sweeps that landed (#5409)
- Where agent sandbox pays in the product, airway first (#5415)
- Multi-region (us) prd, both regions serve with every write in one region (#5386)
- Isolation port flow states the claim deadline and put_file as they are now (#5426)

### ⚙️ Miscellaneous Tasks

- Load environment and a smoke/nightly load workflow with committed baselines (#5240)
- Each CI load run is sent to the oxy-ci trend dashboard (#5248)
- Codeowners names haitrr for crates/decision (#5308)
- Dev seed, a fresh box demos with data and a check says when it stops (#5322)
- Oxyc 0.15.0, the release that knows the llm capability (#5359)
- Hermit queue, issues labelled hermit become pull requests; brain box design (#5320)
- Revert the hermit queue and the brain box design (#5375)
- Sdk 2.38.0 (#5377)
- Migration drops stripe_webhook_events, unused since billing was removed (#5392)
- Daily check that the v8 running oxy functions is within a 14-day patch window (#5397)
- Review proof runs end as an experiment, switched off; the smoke needs only the claimer role (#5421)
- Release 0.5.165 (#5356)

## [0.5.164] - 2026-12-09

### 🚀 Features

- Crabbox ci-replay brings a failed CI run to a box (#4937)
- Crabbox worktrees seed by reflink clone and build at the seed's path, so its incremental cache applies (#4913)
- Crabbox shared box lives 12 h with a warning before its end, and seed warming queues for a build slot (#4965)
- Experiments comparison against the same weeks a year earlier (#4962)
- Crabbox worktrees clone the last settled seed, never waiting on a warm; the seed carries the stand-in shell (#4970)
- Crabbox warm sweeps the seed of units and incremental caches the build did not use, on by default (#4981)
- Crabbox shared box is a c9gd.4xlarge with 3 build slots and a 16 gb swap file as the oom guard (#4976)
- *(crabbox)* Boxes run in Singapore and are reached directly (#4971)
- *(admin)* An Airhouse stats page for storage, compaction, writers and the data-plane pods (#5018)
- Crabbox tags each box with its owner and slug, and just crabbox-usage reports box-hours per person (#5041)
- *(crabbox)* Demo.sh captures screenshots and a recording of the app on a box (#5027)
- *(crabbox)* Headless chromium on every box (browser capability) (#5021)
- *(crabbox)* Choose the box size with up.sh --size, default standard (#5028)
- *(crabbox)* A limit on boxes per person, counted by the coordinator (four each) (#5020)
- *(admin)* Rebuild the airhouse stats page as a monitoring console on airhouse's /api/v1 (#5059)
- *(admin)* Airhouse monitor says how old the health scan is when airhouse answers with an earlier one (#5128)
- Sql-rules lists the tables a read statement reads, or says it is unsure (#5145)
- Custom-app function read plane contracts and invalidation fan-out (#5146)
- UseFunctionQuery, cached declarative reads of readOnly functions (#5147)
- Read plane cache and route door for read-only functions (#5163)
- Function read plane host hooks, read-only gate, read set and write invalidation (#5166)
- Per-pass provider for the reviewer, and the field it would run (#5131)
- *(crabbox)* Live process agent on each box (#5223)
- Oxyc confirmations never wait on an agent (#5226)
- Decision optimize reports each top candidate's holdout score and flags holdout-infeasible tops (#5213)
- Decision optimize demotes a top candidate that breaks a constraint only on the holdout (#5219)
- Decision retention prunes old runs' scenario totals and airhouse detail, and builds past the newest kept (#5236)

### 🐛 Bug Fixes

- Crabbox background cache restore and setup run as transient system services, not setsid children of the ssh session (#4912)
- Eval answer judge reads a verdict the judge gives after its reasoning (#4920)
- Crabbox rjust keeps one box per slug, and a restore is never restarted mid-download by needrestart (#4942)
- Ci puts back the librusty_v8 archive rust-cache prunes, so a v8 lib rebuild links again (#4945)
- Crabbox new worktree dirs start from the seed's tree, so a first sync over a relay sends only the diff (#4948)
- Ci fetches librusty_v8 only from denoland releases into the target dir, and drops a dead windows guard (#4946)
- Crabbox cache drops superseded incremental dirs before packing, so the archive fits a presigned PUT again (#4947)
- Crabbox gc never removes a live worktree's dir or one used in the last 2 h, and refuses to seed over budget (#4949)
- Crabbox rjust writes a stand-in web-app shell when the box has no built dist, so oxy-server tests pass (#4961)
- Just test-filter takes the crates to build, and oxy-server asks for the custom-apps test fixtures it uses (#4960)
- Crabbox up.sh signs the cache urls after the lease, not before it (#4969)
- Web-app keeps the custom apps' light/dark copy in step with the server (#4904)
- Merge train scripts come back under the code-metrics limits (#4992)
- *(ci)* Merge train reads issues and uses the oxyhelper app, so a tick runs live instead of failing with 403 (#4993)
- *(crabbox)* The build cache stops growing with every Cargo.toml change (#4983)
- Test harness sweep leaves a concurrent run's fresh databases alone (#5016)
- Config_definitions implements the four revision reads compileddefinitions gained, so main compiles again (#5044)
- *(crabbox)* Two recipes started together in one worktree no longer crash on the mtime manifest (#5024)
- *(crabbox)* Up.sh waits for a stopped box's name to leave the tailnet before reusing it (#5029)
- Admin tests follow #5026's path fence, and require_workspace checks existence again (#5058)
- A deleted user's session is refused at the custom-app gate, as /api refuses it (#5057)
- Admin path fence runs inside each section's capability guard; require_workspace checks existence (#5056)
- *(crabbox)* Review findings on the size, limit, browser and name-reuse changes (#5064)
- Main after #5067, compile history test seeds unique shas and the canary reads the bare array (#5072)
- Merge train builds its candidate in place, so ci starts on it (#5074)
- Main's code metrics gate, manager.rs back under its recorded size after v3-d3 and v3-d4 (#5078)
- Audit retention prune deletes in bounded batches (#5068)
- Projecthost states its eight fail-open methods, and no production type implements projectcontext directly (#5109)
- Sentry keeps the app-function webhook receiver's errors (#5107)
- Read plane keeps results the host recorded and invalidates on migration and promote (#5171)
- *(preagg)* Retry a rollup table's failed drop in the workspace's next cycle (#5169)
- Read plane end-to-end test imports wire from the runtime crate (#5185)
- Decision spec validation of metrics, finite numbers, seed, per_entity and narrowed defaults (#5189)
- Decision search halving keeps half the non-baseline survivors beside the baseline (#5190)
- Decision isolate answer columns must tile the buffer, and top-level Math.random is seeded (#5191)
- Decision runs survive a lost claim, withhold note aggregates, queue comparisons whole, store safe errors (#5192)
- *(oxyc)* Accept the automation inputs the rust loader accepts (#5214)
- Sdk validate-parity fixture no longer names a private server source path (#5218)
- Decision run deadline and cancel cut a hung input read while it prepares (#5235)

### 🚜 Refactor

- The TaskQueue and TaskStore ports in agentic-core and the queue's adapter (domain ac1c) (#4929)
- Eval builds its workspace context through its own context port, off workspace-runtime (domain s3-3c) (#4905)
- A child's outcome row and retire_run's halves go through the queue and ledger ports on one transaction (domain ac1b) (#4938)
- The sync loader moves onto the workspace sql port and oxy's legacy connector is deleted (domain s7 f8 ii) (#4897)
- The custom-app gate authenticates through a kernel port, clearing custom-apps -> oxy-auth (domain ca5-2c) (#4909)
- Custom-apps reaches the platform database through the kernel port, the master key as a value (domain ca7-1) (#4939)
- TaskExecutor and the task registries move to agentic-core; a resume reads a LedgerRun (domain ac1a) (#4941)
- Hosts config and the pure host parsers move to the kernel, taking the config as an argument (#4944)
- App-core stops naming oxy-host-dispatch: shims go, hosts and link bases join the host cluster (domain s2-c) (#4911)
- Agentic-airway no longer depends on agentic-runtime; automation names its policy from core (domain ac1d) (#4943)
- App-core opens the platform database through the kernel port at five sites, not oxy-platform (domain s2-d) (#4916)
- Automation's decision commit goes through RunLedgerTx and TaskStore, clearing automation -> agentic-runtime (domain ac1d) (#4955)
- A sandbox agent token skips the production AppAccess door at one named place (domain ca5-3) (#4919)
- Listener settings and chat's listener seam move from app-core and api-threads to oxy-server (domain s2-e) (#4926)
- Env request errors move to the kernel as data, and custom domains reach the routing cache through a port (#4951)
- Experiment jobs open their workspace through their own port, off workspace-runtime (domain s3-3d) (#4930)
- The custom-app gate takes the hosts as an argument instead of reading the process's (#4954)
- Semantic surface runs sql, scans and rollups through ports, off workspace-runtime (domain s3-3d) (#4931)
- Orchestrator names core's vocabulary, the root-run readers join the run ledger, two queue constants go to core (domain ac1e-0a) (#4964)
- Custom-apps storage jobs claim through a fleet-claims port, workspace-actions trait to the kernel (domain ca6-1) (#4936)
- World-model reaches the warehouse, scans and its custom-app boundary through ports, off workspace-runtime (domain s3-3d) (#4934)
- The coordinator holds ports, not RuntimeState, and writes a child's end through RunLedgerTx and TaskStore (domain ac1e-0b) (#4967)
- Pod router and its states move to oxy-server, observability handle to oxy-observability (domain s1-6b) (#4963)
- The driver host builds each workspace's context and owns its cache, taking oxy-commands off workspace-runtime (domain s3-4) (#4940)
- Custom-apps reads the sql rules from the kernel, not through airhouse (#4966)
- The queue's dead letters and retire_run go through ledger and queue ports (domain ac1e-0c-1) (#4968)
- Custom-app usage sink is a required argument, its airhouse adapter in the surface (domain ca8) (#4972)
- Seam routers are applied routers, lifted into AppState's tree once at the composition root (domain s1-6a) (#4977)
- Custom-apps names the gate's answer from the kernel, not through host-dispatch (domain ca9) (#4978)
- The run store, run control, agentic state, fire and backfill take injected queue ports (domain ac1e-0c-2a) (#4980)
- Queued answers and the queued-run reads take the queue port from AgenticState (domain ac1e-0c-2b) (#4982)
- The metric tree's pure ops move from oxy-semantic into oxy-airlayer-compat, cutting a v3 kernel edge (v3-a) (#4979)
- Servability, the toast webhook and workspace health read revisions through the port (domain s2-f1) (#4975)
- The schedule seeds and the automation seed queue through an injected TaskQueue (domain ac1e-0c-2c) (#4984)
- Surface tests build their own state, and the dead AppState gate helpers go (domain s1-6c-1) (#4989)
- Custom-apps gate connects through the platform port and takes its sentry mark from the surface (domain ca10) (#4991)
- Agentic-semantic folds into oxy-airlayer-compat as its query module, cutting a v3 kernel edge (v3-b) (#4988)
- The ide relay and the role middleware move to oxy-server, custom-apps reaches the factory through a function relay port (domain s2-j) (#4990)
- The bundle cache moves to the custom-apps surface and the host mints the drain's sentry hub, custom-apps names no telemetry (domain ca11) (#4994)
- AppState moves into oxy-server, and app-core stops naming oxy-observability (domain s1-6c-2) (#4995)
- Task deps drop the runtime host's ports, which only oxy-server's executors read (domain s2-h1) (#5001)
- Custom-app function runs queue through an injected TaskQueue (domain ac1e-0c-2d) (#5002)
- Oxy drops its dead github module and the oxy-platform re-export shims, callers name oxy_platform (domain s7-6) (#5000)
- Custom-apps agent names its request helpers from wreq, compat and oxy-shared, not workspace-runtime (domain s3-ca-d1) (#5003)
- Build checks open the app's workspace through a BuildChecksWorkspaces port, not workspace-runtime (domain s3-ca-a) (#5005)
- RuntimePorts leaves app-core, and app-core stops naming agentic-runtime and agentic-connector (domain s2-h2) (#5006)
- Workspace-manager extractors get port twins in oxy-workspace-request, published beside oxy's (domain s7-3a-1) (#5007)
- Servability moves into oxy-compile, and the working-copy database rule beside the world model (domain s2-f3) (#5008)
- The write hold, the statement classifier and the JSON row sinks move into agentic-connector (domain s3-ca-b) (#5009)
- The preview Airhouse connector, its ports and values move into agentic-connector (domain s3-p1) (#5010)
- Api-slack resolves revisions through the CompiledRevisions port, not compiled_reader (domain s2-f2b) (#5011)
- Api-custom-apps reads compiled config through ports, not compiled_reader (domain s2-f2a) (#5012)
- World-model opens workspaces through a read-only opener, a guard seals ide router state (domain s7-3a-2) (#5013)
- Custom-app function seams over the workspace runtime move up to oxy-server (domain s3-ca-c) (#5014)
- Compiled_reader moves from app-core into oxy-compile-runtime (domain s2-f2c) (#5015)
- Api-previews opens previews through a PreviewContexts port, not workspace-runtime (domain s3-p2) (#5017)
- The custom-app data plane reads the workspace runtime through its own port (domain s3-7 ca-d2) (#5023)
- The authz enforcer opens its own platform database, and contracts-authz drops sea-orm (domain t0-c1) (#5022)
- The custom-app ask and automation run take their caller's context through the surface port (domain s3-7 ca-d3) (#5030)
- Automations, tenancy, workspaces, threads and airway take the port workspace-manager extractors (s7-3b-i) (#5031)
- Oxy-workspace-runtime re-tiers to t3, deleting its seven s3 domain-edge lines (domain s3-7) (#5032)
- Contracts-authz owns WorkspaceRole and UserStatus, converted by exhaustive match (domain v3-e1) (#5033)
- Oxy-previews names no airhouse, its ddl adapter moves to api-previews (domain d) (#5034)
- Metric-monitoring takes the port workspace-manager extractor, so oxy is a dev-dependency only (s7-3b-iv) (#5040)
- Eval and experiment take the port workspace-manager extractors (s7-3b-ii) (#5036)
- Semantic and world-model take the port workspace-manager extractors, so neither names oxy (s7-3b-iii) (#5042)
- Contracts-authz owns OrgRole and the org row shapes, and drops entity (domain v3-e2) (#5035)
- Threads drops a dead writer, workspace-config takes port extractors and oxy's sync cache reader (s7-3b-v-a) (#5048)
- Admin scope resolved once at the staff gate, one list pagination contract (#5026)
- May_open_non_production drops the database argument it no longer reads (#5045)
- Duckdb_s3 and redact move from oxy-shared into oxy-config (domain v3-d1) (#5046)
- The local duckdb pool moves from oxy into agentic-connector beside its port, so api-experiment names oxy only in tests (s7-4b) (#5047)
- Eval's oxy test opens the local working copy through the caller's opener, so eval names no oxy (s7-3b-v-b) (#5050)
- Slack opens workspaces through a new open_working_copy_by_id opener method; oxy is test-only (s7-3b-vi-a) (#5053)
- Workspace details read protected branches through the opener; oxy is test-only in api-workspaces (s7-3b-vi-b) (#5054)
- Scandir hands out plain parts and compat's layersource loads them, cutting oxy-config -> compat (domain v3-c) (#5052)
- Oxy re-tiers to t3, dropping the old workspace extractors and its three s7 domain-edge lines (domain s7-5) (#5060)
- Oxy-config returns its own configerror for the leaf family, through a kind-code seam (domain v3-d2) (#5051)
- Metric-monitoring drops its unused compile_host state field (#5062)
- The workspace role extractor moves to oxy-workspace-request and contracts-authz drops axum (v3-f prep) (#5055)
- App-core drops four oxy-auth uses; token parse and usage prune move to oxy-server (q1 p0-p1) (#5063)
- Secretresolver moves into oxy-config answering a widened configerror (domain v3-d5) (#5065)
- Explorer, compile history and dead-letter page on the admin list contract (#5067)
- Custom-app batch writes take the door's admin scope; /api/admin/apps move decided against (#5069)
- App-core signs and reads the session through a kernel sessionauthn port, not oxy-auth's session key (q1 p3) (#5066)
- Oxy-config model getters, managed secrets and artifacts return configerror (domain v3-d3) (#5071)
- The workspace_source ports answer configerror, not oxyerror (domain v3-d4) (#5073)
- Oxy-config drops oxy-shared, deleting its v3 edge (domain v3-d6) (#5077)
- Agentic-http importers take runtime CRUD items from agentic-runtime, shrinking the re-export backlog by 44 (#5079)
- Contracts-authz folds into oxy-authz, deleting the last authz v3 edge (domain v3-f) (#5070)
- Auth types drop the users-row from impl and axum statuscode, service standing on the credential (q1 p4a) (#5075)
- Api-metric-monitoring importers take oxy-metric-monitoring items from their owner, backlog -39 (#5081)
- Workspace-runtime uses workspace-request's sql wire types, deleting its duplicate copies (#5091)
- Oxy-semantic parses text it is handed, the directory and file reads move to oxy-compile (kernel purity) (#5093)
- The custom-app gate's authn moves from app-core into oxy-auth (q1 p2) (#5084)
- Authenticated users carry the kernel's user status, not the entity enum (q1 p4b) (#5094)
- Composition crates import task vocabulary from agentic-core (ac1f-2) (#5095)
- Re-export backlog batch 3, surfaces import from the owner or narrow to pub(crate), backlog -45 (#5096)
- Oxy-airlayer-compat drops sea-orm, its monitoring port generic over the database (audit b8) (#5097)
- Authenticateduser and credentialcontext move into oxy-authz, clearing the domain backlog (q1 p5) (#5098)
- Surfaces import task vocabulary from agentic-core (ac1f-3) (#5099)
- Oxy-api-previews re-exports only what it owns (re-export backlog batch 4) (#5100)
- Four crate tiers and depth 3, domain cores beside infrastructure (domain flip) (#5076)
- Serve and worker bodies move to oxy-commands behind boot/serve/worker host ports (domain g-root-a part 2, b7) (#5101)
- Rename package oxy-auth to oxy-authn (#5102)
- Custom-app admin lists send the list contract's link and total headers beside their envelopes (#5086)
- StuckRun and NoopTaskRouter move to agentic-core; record the airconductor decisions (ac1e-0d) (#5108)
- Rename package oxy-app-core to oxy-surface-core (#5106)
- Rename package oxy-server-authz to oxy-access (#5104)
- Rename package oxy to oxy-config-loader (#5110)
- Identity domain folder, crates/identity/{core,api,api-frontline} (#5103)
- Tenancy domain folder, crates/tenancy/{core,api,api-workspaces,api-operating-graph} (#5105)
- Admin console detail pages split into per-section components (#5085)
- Admin handler files split by resource, fat handlers thinned (#5088)
- Custom-apps integration fixtures move to test-utils/harness/custom_apps (ca-split A1) (#5114)
- Path-keyed guards read one list of custom-apps crates (ca split A2) (#5115)
- Custom-apps split B1, cut the core-internal back-edges (usage, app_migrations) (#5125)
- Custom-apps split B2, nonproduction destinations sink into the core (#5126)
- Custom-apps split B3a, event store sinks into oxy-custom-apps data/ (#5127)
- Sql_kind moves to oxy-sql-rules, custom-apps split B2 prep (#5129)
- Oltp branch cut, sandbox schema and outbox target to the kernel, custom-apps split B2 prep (#5130)
- Custom-apps split B2b, env_policy sinks into oxy-custom-apps runtime/ (#5148)
- Custom-apps split B3b, migration ledger reads sink to the core and callers import core paths (#5149)
- Custom-apps split B4, events queue function runs instead of calling functions (#5150)
- Custom-apps split B5, function requests are served by serve through a FunctionInvoker port (#5151)
- Custom-apps split B8, launcher and custom-domain admin routes join admin (#5152)
- Custom-apps split B8b, the invocations console listing and logs helpers move to admin (#5153)
- Custom-apps split B6a, the sandbox publish halves move to publish (#5154)
- Custom-apps split B4b, the dev seed queues function runs through the FunctionRuns port (#5155)
- Custom-apps split B6b, the console's publish entry points and app_lifecycle move into publish (#5157)
- Custom-apps split C2, events and OLTP-change vocabulary become oxy-custom-apps-data (#5158)
- Custom-apps plane vocabulary moves into oxy-shared, unblocking the runtime cut (#5159)
- Custom-apps split B7b, the publish-saga adapters move to oxy-server (#5161)
- Custom-apps split C3, the function runtime vocabulary becomes oxy-custom-apps-runtime (#5162)
- Custom-apps split B7, the residual publish steps become Publisher ports (#5160)
- Custom-apps split B7c, saga adapters move to oxy-server and the last audit rows into publish (#5164)
- Custom-apps split C10a, the console reaches the publish saga through a port (#5167)
- Custom-apps split C10b-prep, publish stops reaching into the rest of the crate (#5170)
- Custom-apps split C5-prep, events and oltp stop sharing code with the rest of the crate (#5176)
- Custom-apps split C6-prep, environments stops sharing code with the rest of the crate (#5179)
- Custom-apps split C7-prep, serve stops sharing code with the rest of the crate (#5178)
- Custom-apps split C5, events and oltp become the data surface crate (#5181)
- Custom-apps split C10b, publish becomes its own crate (#5177)
- Custom-apps split C6, environments becomes its own surface crate (#5182)
- Custom-apps split C7, serve becomes its own surface crate (#5184)
- Build the functions runtime unconditionally, drop the custom-app-functions feature (#5197)
- Custom-apps split C8-prep, functions loses its admin and usage edges (#5212)
- Remove the legacy --local serve mode (#5206)
- Remove the legacy local mode from the web app (#5210)
- One automation task schema for validation and the runner (#5201)
- Retire exec_runtime and the async-openai dependency (#5198)
- One slack send path with rate-limit retry and typed errors (#5199)
- Observability drops the removed duckdb, postgres and airhouse backend labels (#5203)
- The decision host is always present now the functions runtime always builds (#5205)
- Api-notifications imports compose, input, links and recipients from oxy-notifications (#5202)
- One semantic model parser, oxy-semantic keeps only the JSON-schema types (#5204)
- Custom-apps one function for the promote-time apply of a build's files (#5216)

### 📚 Documentation

- *(crabbox)* One short guide and a much shorter agent skill (#4956)
- Comments and docs stop naming app-core's deleted host-dispatch shims after s2-c (#4958)
- Custom-apps build_store names the moved bundle cache in words, not a broken intra-doc link (#4999)
- Server-authz names AppState at its oxy-server path (#4997)
- Crate names follow the tier, with the post-flip rename list (#5061)
- Crate names carry no tier marker; oxy is internal-only; app-core becomes oxy-surface-core (#5080)
- Domain-boundaries matches today's tiers, names and folders (#5090)
- Llrt ruled out as a deno_core replacement, with the measurements and the method (#5120)
- Where the Anthropic bill goes, and why AWS self-hosting loses (#5116)
- Driving Crabbox without an always-on laptop (#5121)
- Corrections from the review of the three LLM-cost docs (#5122)
- Crabbox skill says when and how to lease one box per parallel change (#5141)
- Crate tiers are four with depth 3, backend-architecture catches up with crate-layers (#5175)
- Shorten the LLM cost analysis by a fifth, losing no figure (#5188)

### ⚡ Performance

- One review schema, so a round writes its cache prefix twice not four times (#5117)
- Compiled config is cached by revision, not re-read and re-parsed per request (#5132)
- Custom-app result cache collapses concurrent identical queries and serves bytes without copying (#5133)
- Custom-app data-plane json responses are compressed (#5134)
- Orchestrator writes a run's events in batches, not one insert per token (#5135)
- Web-app entry no longer preloads chart, graph and highlighter code for routes it has not opened (#5136)
- Workspace requests drop a duplicate workspaces read and load authz facts concurrently (#5137)
- A served chat run reaches its first llm call without a second preflight or serial probes (#5138)
- A function invocation reuses one oltp connection across its statements (#5140)
- Custom apps kick first-screen queries before the bundle parses (#5143)
- Custom-app hooks take first-screen data from the page boot request (#5142)
- Custom-app boot endpoint runs a first screen's queries in one streamed request (#5144)
- Review passes send a reviewer's prompt, not the coding-agent preset (#5123)
- Admin apps list loads faster and reads calmer, catalog rebuilt for managing (#5231)
- Decision engine applies held per-entity values in one pass, not rows x held (#5233)

### 🧪 Testing

- Lifecycle flow asserts the card's rows and pill, and its judge checks only for an error (#4950)
- Web vitest setup registers testing library cleanup once for every jsdom file (#4953)
- Fleet-assert stops promoting a ?branch= request to IdeOnly, as the role middleware has since #4006 (#5037)
- Authz parity snapshot pins crew and store-ops decisions (#5039)
- The forwarded-functions test shows the stream it got when the done frame is missing (#5043)
- Surface scanners find api crates by package name, ahead of the folder moves (#5082)
- Sentry marker guards for the custom-apps split (A3) (#5113)
- Read plane end to end through the route on a real app database (#5180)
- Custom-app sandbox coverage in CI, and the oxy-custom-app-testing skill (#5229)
- Guards for Airhouse DDL keys, undecorated warehouse tags, and NOT NULL columns a revert can't write (#5232)

### ⚙️ Miscellaneous Tasks

- Merge train merges labelled prs one at a time, refreshing one that shares a crate with what main merged since (#4917)
- Merge train tests stale prs on a candidate branch, several at a time, and squash-merges what passed (#4922)
- Train-tested runs on every event and answers false off main, so pull requests run their tests again (#4957)
- Web-app dependencies to latest (#4959)
- Just coupling reports which crates change together in the same PRs, from git history (#4974)
- Crate layering checks re-exports, so a pub use of another workspace crate is listed or allowed by rule (#4973)
- Sdk 2.36.0 (#4987)
- Quick checks run the crabbox script tests, and cache-guards' up.sh stub prints the slug line (#4985)
- People catalog app takes sdk 2.36.0 (#4986)
- Every job allowed on ARC takes its runner from a variable, with WarpBuild as the fallback (#4996)
- A pull request leaving draft starts the catalog-apps check (#5038)
- *(crabbox)* Cache block in .crabbox.yaml, and why crabbox's cache commands and volumes are not used (#5019)
- Crabbox shared box caps cargo jobs per build slot at ceil(vcpus / slots) (#5087)
- Delete back-compat re-exports whose one release has shipped (#5092)
- Sentry filter drops pins for deleted crates, and .github comments point at telemetry's sentry_config (#5089)
- Crate-layers maps crates to domains and refuses cross-domain adapter edges (#5111)
- Table-ownership report, which domains touch tables they don't own (report-only) (#5112)
- Bca baseline drops the 165 entries that no longer match an offender (#5118)
- Review-gate passes only an LGTM, so an open finding holds the merge (#5139)
- Bca baseline drops entries for code that no longer exists (#5156)
- Drop the stale check-deps script, the crate-layering check covers its rules (#5173)
- Custom-apps split leftovers, schema limit pinned, snapshot-window warning once, stale bca entries (#5174)
- Nextest lists flaky tests by name in the final summary (#5183)
- Refresh the code-metrics baseline for moved and removed functions (#5172)
- Drop the orphaned eval test-run tables (#5196)
- Untrack the localhost dev TLS key and generate it on demand (#5209)
- *(crabbox)* Boxes live up to 24 hours instead of 4 (#5215)
- Remove the unused oxy-airform crate (#5195)
- Review-gate passes a review whose only open findings are nits (#5220)
- High-risk-approval recommends an approval instead of failing without one (#5222)
- Catalog apps move to oxy-hq/customer-apps (#5225)
- Drop the unused run_sequences and app_definitions tables (#5207)
- Report mutants the tests miss in changed data, airhouse and custom-app code (#5230)
- Release 0.5.164 (#5186)

## [0.5.163] - 2026-12-03

### 🚀 Features

- Oxygen nexus, the admin console and the partner console take the reference design (#4484)
- *(custom-apps)* The data flow map draws the change table, the current-state view and excluded columns (#4490)
- Airway 0.1.67, amazon_ads sp_targeting and eight entity-list snapshots (#4495)
- Eval runner grades run behaviour with a per-case expect block (#4509)
- React analytics runs verified queries as written, tagged verified_sql (#4528)
- Custom-app promote checks, every staging build is checked and a promote waits for the checks an app requires (#4250)
- React analytics asks which one when a question depends on who is asking (#4541)
- React analytics reads a covering live rollup for a semantic query, like the fsm (#4544)
- Airway 0.1.68, sp_api ledger_summary merges instead of appending (#4547)
- React analytics asks a clarifying question through ask_user, never as answer text (#4548)
- React analytics runtime gets the metric-tree tools (#4560)
- React analytics runtime gets the anomaly tools (#4567)
- React serves analytics runs no person can answer, with no ask_user (#4595)
- Slack and the workspace health probe follow the react_runtime flag, with no ask_user (#4599)
- React serves clickhouse agents under the server's readonly=1, and records which other databases could follow (#4601)
- React analytics runs record metric usage through the metric sink, as the fsm does (#4604)
- React ignores config keys it cannot honour and logs them, instead of refusing the agent (#4623)
- Count analytics runs that fall back to the fsm, with the reason (#4625)
- React is the default analytics runtime; the react_runtime flag defaults on (#4622)
- Oxy test and evals run analytics agents on react by default, falling back to the fsm only when react cannot serve (#4631)
- Staff workspace dry runs run analytics agents on react (#4638)
- React reads airhouse_managed read-only on held hosts (#4645)
- React reads airhouse_managed in staff dry runs on a read-only preview reader (#4649)
- *(oltp-changes)* Per-org sync interval, sync now and status (#4687)
- *(admin)* Show each org's OLTP→Airhouse sync on the Data flow page (#4689)
- Catalog apps, an app built once is installed into many orgs (#4602)
- Catalog installs answer route calls to their catalog app's functions (#4621)
- Web-app org logo wherever an org is listed, not its initial (#4701)
- Agentic run tree's event log carries the time each event was written (#4630)
- Web-app takes the design system on every page, not only the home and the shell (#4478)
- React answers from what it found when a run hits its budget (#4711)
- Catalog installs keep records in their own store, with People as the first app (#4704)
- Crabbox edit loop as one run (rebuild-app.sh) (#4728)
- *(telemetry)* Health gauges for the OLTP change stream and app events relays (#4729)
- Built-in apps, installed by oxy into every org, with a staff catalog page (#4730)
- Crabbox box limit in up.sh and a README for developers (#4741)
- People app rebuilt on the custom-app design system, with a new icon (#4764)
- Home lists built-in apps in Your apps, with an icon cover (#4763)
- *(crabbox)* Open the app on a box at its private address, over the private network (#4807)
- Crabbox shared box for all worktrees (rjust), up.sh --no-app, local disk at /work, apt time limits, nextest (#4805)
- Web-app admin oltp, catalog and airhouse as column browsers (#4833)
- Web-app compile revisions and internal jobs failures as column browsers (#4836)
- Web-app admin tenants as one column browser: org, its pages, its members and workspaces (#4838)
- Web-app admin observability as a column browser of orgs and console pages (#4837)
- Crabbox boxes join the private network on graviton5, so a laptop's changing ip never cuts one off (#4843)
- Crabbox build cache refreshes from ci on every push to main (#4860)
- Crabbox coordinator login script and instructions (#4862)
- Crabbox rjust warm-seed keeps the shared box's seed at main; up.sh and rjust follow a suffixed slug (#4852)
- Admin tokens, audit log and users lists findable at 100x (#4892)
- Admin lists ready for 100x: ColumnPane in the kit, virtualized; orgs and apps paged by the server (#4890)
- Admin top bar takes each browser page's bar, and its console controls condense (#4925)
- Crabbox runs are recorded on the laptop and can be read back (#4932)

### 🐛 Bug Fixes

- Freshness probes quote schema.table per part and skip views defined by sql (#4472)
- Scheduler crud test no longer fails between 08:00 and 09:00 utc (#4491)
- React starts build read-only connections first, so no unused role credential is minted (#4492)
- The airway lineage graph keeps its measured node sizes across live updates (#4494)
- Builder change graphs and the relationship chart keep their measured node sizes across live updates (#4496)
- React eval runs use the read-only connectors, so a react eval can run on airhouse_managed (#4522)
- Eval runs read rollups through the node's preagg cache, as a served chat does (#4526)
- Demo views and verified queries name airhouse tables, so a read-only credential can read them (#4527)
- Airhouse connector classifies a comment-led select as a query, not ddl (#4534)
- Headless analytics runs forward the platform's rollups, so an eval can be answered from a pre-aggregation (#4535)
- Headless fsm runs get the metric-tree and anomaly tools a served chat gets, so an eval can call them (#4556)
- Main builds again: server manifest lists oxy-platform once, cookie-session stand-in implements seal and open (#4569)
- Anomaly store reads plain-date period bounds and refuses unreadable ones (#4568)
- Chat anomaly detection parses warehouse buckets, scores the whole asked period, and reports days with no row (#4583)
- Agentic browser judge reports its verdict via a forced tool call, so a mistyped nonce cannot fail a pass (#4598)
- React refuses an analytics agent whose context lists automation files, so it stays on the fsm (#4605)
- Metric-tree runner and projection read one timezone from the compiled monitor config (#4618)
- Agentic context root refuses the empty path instead of globbing the cwd (#4634)
- Analytics context globs never read files outside the workspace, on the fsm as on react (#4647)
- Run usage counts react's input tokens once, from llm_end (#4651)
- Admin app activity tables scroll instead of clipping, label visitors with no email (#4665)
- Production error surfaced by weekly Sentry triage (#4663)
- *(preagg)* Cap concurrent rollup rebuilds so a generation change can't OOM the worker (#4685)
- *(publish)* Say which setting refused a publish, not always the workspace's Oxy access (#4697)
- Crabbox scripts print no presigned cache URL and keep the laptop awake (#4717)
- Web-app leave the admin billing queue out of the org logo change (#4702)
- Ci web unit tests' typecheck timeout, vitest suite pre-bundles phosphor icons (#4716)
- *(preagg)* Write a pulled rollup to Parquet in chunks, not one multi-GB VALUES statement (#4719)
- Experiment read-back reads its own view's date (#4693)
- Agentic-connector join-key detection is bounded, so a wide schema cannot OOM a new connection (#4733)
- *(oltp-changes)* One org per writer schema in a shared Airhouse tenant (#4732)
- Bound every server-side in-process DuckDB's memory, threads and spill (#4734)
- Rollup rebuilds drop their transient warehouse tables and sweep leftovers (#4762)
- Custom-app lifecycle card holds its state until a publish's row and build history agree (#4757)
- Web-app rail glyph back in sync with the sdk copy (#4758)
- Warehouse connectors read the schema on first use and never answer an empty schema on failure (#4760)
- Preagg leftover-table sweep off by default (urgent) (#4778)
- Ci review-gate tolerates an empty status-post response (#4784)
- Oxy-custom-apps function runs read through RunStore after the #4813/#4814 merge (#4835)
- Web-app failure and revision lists gate on their own fetch instead of reading empty (#4842)
- Crabbox cache refresh never moves latest.json backwards or prunes the cache it names (#4856)
- Crabbox ci cache gives every source file a distinct mtime (#4863)
- Eval execution grader connects to airhouse_managed databases as the caller (#4870)
- Admin internal jobs group one fault as one cause and name every count's window (#4887)
- Admin console prod-writing controls move out of reading height, and admin text meets AA (#4894)
- Admin console stops calling stale health, refused compiles and retired workers all clear (#4891)
- Sdk shell stops the light/dark flicker when many apps are open at once (#4888)
- Admin home counts users in no org exactly, from the no-org users list total (#4910)
- Verify-ci-cache counts distinct crates and reports oxy-server's web rebuild apart (#4886)

### 💼 Other

- Oxy core drops its unused cdylib output (#4681)
- The commit sha is stamped into the oxy binary only, not into library crates (#4683)
- Bump airway to 0.1.69 (sp_api catalog_parents) (#4714)

### 🚜 Refactor

- App-core stops depending on agentic-http (AgenticState moves to agentic-pipeline) (#4497)
- Tenancy stops depending on app-core (its surfaces write the access audit row) (#4498)
- Previews stops depending on custom-apps (pin check to app-core, preview settle to custom-apps) (#4499)
- Custom-apps stops depending on tenancy (the access write wrapper moves to api-tenancy) (#4500)
- Compile-runtime stops depending on previews (a driven port queues the change check) (#4501)
- Compile-runtime stops depending on custom-apps (is_safe_relative_path moves to oxy-shared) (#4503)
- Agentic-semantic stops depending on agentic-connector (the build plan's warehouse calls move to oxy-preagg) (#4504)
- Usage-report stops depending on custom-apps (the report's collect moves to api-billing) (#4505)
- Oxy-platform stops depending on oxy-telemetry (pool metrics through the otel global meter) (#4508)
- Move the post-promote rollup nudge into oxy-compile-runtime (oxy-preagg drops agentic-pipeline) (#4510)
- Move the users query filters and DbFailure from oxy-platform into entity (#4511)
- Oxy-feature-flags loads through a FlagDb port, not oxy-platform (#4512)
- Delete the unread SchemaCatalog cache that AgenticState carried (#4515)
- Oxy-auth's UserService connects through an AuthDb port (#4514)
- Agentic state and its thread lookup move down to agentic-runtime (oxy-app-core drops agentic-pipeline) (#4516)
- The rest of oxy-auth reaches the platform through AuthPlatform (oxy-auth drops oxy-platform) (#4517)
- Oxy-shared names http types through the http crate, not axum (#4520)
- Usage-report owns its email template, EmailMessage moves to the kernel (#4521)
- Process role and route matcher move to the kernel (#4523)
- Custom-app result cache moves to workspace-runtime, its only caller (#4524)
- Schedule reconciles move to agentic-runtime, compile-runtime drops agentic-pipeline (#4525)
- Preview automation vocabulary moves to agentic-runtime, previews drops agentic-pipeline (#4529)
- Compile-runtime reads compiled config through a port and drops oxy-app-core (#4531)
- Revision servability moves to oxy::config, previews drops oxy-app-core (#4530)
- Custom-app gate runs in the surface, workspace-runtime drops oxy-custom-apps, depth 6 (#4532)
- Custom-app context's staging pin is read-only outside the gate (#4537)
- Sentry_config moves to oxy-telemetry, its owner, and oxy drops oxy-telemetry (#4542)
- Execution_analytics moves to oxy-observability, its owner (#4543)
- Usage_probe moves to oxy-custom-apps, its owner (#4545)
- Api and custom-apps name agentic runtime types at agentic-runtime, dropping four tier_edges lines (#4549)
- Preview sample and http review vocabulary move down to agentic-runtime, dropping two tier_edges lines (#4550)
- Freshness duration format moves to oxy-shared, so workspace-health drops metric-monitoring (#4551)
- The airhouse tenant client moves from oxy-cameras to airhouse::tenant, so custom-apps drops cameras (#4553)
- The preview pin takes its staff check as a parameter, so previews drops server-authz (#4552)
- Oxy stops re-exporting execution_analytics, dropping its oxy-observability edge (#4559)
- Kernel PlatformDb port in entity, AuthPlatform built on it (#4561)
- Move airhouse http routes to new oxy-api-data-plane crate, cut airhouse -> oxy-auth (#4562)
- Cut oxy -> oxy-auth, callers build AuthPlatform on ProcessPlatformDb (#4564)
- Airhouse broker and provisioner take the kernel platformdb port, cut airhouse -> oxy-platform (#4565)
- Move oltp http routes and the data-plane admin sections into oxy-api-data-plane, cut oxy-oltp -> oxy-auth (#4566)
- Move identity, stored kind, account standing and app grants into oxy-authz, re-exported one release (#4570)
- Oltp seals credentials through the kernel platformdb install, cut oxy-oltp -> oxy-platform (#4571)
- Contracts-authz driver port with a plain caller and the enforcer trait, held on app state (#4574)
- App-core asks billing through a SubscriptionGate seam, cut oxy-app-core -> oxy-billing (#4575)
- Tenancy audit event takes a two-field audit actor, cutting oxy-tenancy -> oxy-server-authz (#4576)
- Move caller parts, role caps, factory checks and three caller reads below oxy-server-authz (#4577)
- Contracts-authz caller carries its enforcer, plus partner reach, request facts and preview reads (#4578)
- Custom-apps enforces through the caller's enforcer port instead of oxy-server-authz functions (#4584)
- Custom-apps takes the contracts-authz caller, server-authz dev-only (C3b-2) (#4588)
- Workspace-runtime enforces through contracts-authz, server-authz dev-only (C4b) (#4586)
- Route-catalog takes each route's role from its caller and no longer depends on oxy-app-core (#4589)
- Oxy-identity writes audit rows through a kernel AuditSink port, not oxy-app-core (D3) (#4590)
- Move pure custom-app vocabulary from app-core to oxy-shared (#4594)
- Move the session cookie parser and user_agent down to oxy-shared (d5 prep) (#4596)
- Workspace-health reads compiled config through a port and drops oxy-app-core (d5 prep) (#4597)
- D5 re-tiers app-core to t2 over a new t1 oxy-host-dispatch (45 -> 32 tier lines) (#4600)
- Depth e1 moves instance_scope_filters into workspace-runtime, cutting wr -> oxy-world-model (#4606)
- Resolvedmodelinfo and llmvendor move to agentic-llm, workspace-runtime names them there (depth e8) (#4609)
- E2 moves preagg_executor into oxy-api-semantic and cuts workspace-runtime -> oxy-preagg (#4610)
- Depth e5 moves metric-tree and anomaly ports to airlayer-compat (32 -> 31 tier lines) (#4608)
- Depth e8b takes workspace-runtime, api-custom-apps and api-experiment off agentic-analytics (#4611)
- Depth e4 (1/3) moves the preview pin and read-only table into workspace-runtime (#4612)
- Depth e9a moves metric_tree_series and the opportunity support floor to airlayer-compat (#4614)
- Workspacecontext splits into three pieces by owning crate, workspace-runtime drops agentic-automation (depth e7) (#4613)
- Depth e4 (2/3) puts preview schemas and the sandbox check behind wr's airhouse port (#4615)
- Depth e3 (1/3) adds the lazycompile port in oxy-compile and a required appstate.compile_host (#4616)
- Depth e9c moves the metric-tree projection core into metric-monitoring (#4617)
- Depth e3 (2/3) moves workspace-runtime onto a required runtimehost for the lazy compile (#4619)
- Depth e3 (3a) moves compiledispatcher to agentic-runtime and makes the dispatcher a required host port (#4620)
- React analytics stops importing the fsm solver, so the fsm can be deleted alone (#4624)
- Depth e3 moves the compile dispatcher to oxy-server and cuts workspace-runtime off compile-runtime (#4626)
- Depth e9d puts the monitoring ports in runtimehost, cutting workspace-runtime -> metric-monitoring (#4627)
- Depth e4 (3/3) makes oxy-previews a dev-dependency of workspace-runtime (#4629)
- Custom-app functions take a required query executor instead of a request extension (#4633)
- Depth e6 (1/5) moves the facade's plain platform types down to agentic-runtime and agentic-semantic (#4636)
- Generate the sdk and oxyc host-op contract from the rust registry (#4640)
- Depth e6 (3/5) moves the queued-run sequence into agentic-pipeline (#4644)
- Depth e6 (2/5) splits projectcontext into four t1 pieces with a forwarding blanket impl in the facade (#4646)
- Depth e6 (4/5) moves the chat and memory-merge executors up to oxy-api-threads (#4648)
- Depth e6 (5/5) cuts oxy-workspace-runtime off agentic-pipeline (resolvers up, platformpublisher port) (#4650)
- Depth e10 (1/2) serve_mode, specificity and the ide-state marker to the kernel (#4652)
- Depth e10 (2/2) write_hold, sql_kind and preagg_context to the workspace runtime (#4653)
- Depth e10 (3/N) preagg as plain values, request pins to the kernel, the ide relay behind a port (#4654)
- Depth e10 (4/N) the revision resolver and the airhouse pool ceiling behind required ports (#4655)
- Depth e11 oxy-workspace-runtime off oxy-app-core, depth 6 to 5 (#4657)
- Depth f2 workspace-health drops oxy-usage-report (#4656)
- Depth agentic-4 a1 agentic-ports takes the platform handle (#4658)
- Depth e12 oxy-workspace-runtime re-tiers to T2, 16 tier lines go (#4659)
- Depth f1 oxy-airlayer-compat to the kernel (#4660)
- Depth f4 oxy-test-utils re-tiers to T2 (#4661)
- Depth p1 oxy-preagg off agentic-automation (#4664)
- Depth agentic-4 a2 run vocabulary and domain-free run behaviour to agentic-ports (#4667)
- Depth g0c secrets store moves to oxy-platform, kernel SecretResolver (#4673)
- Depth g0a repoint oxy shims to their owners, probes to the kernel (#4670)
- Depth g0b servability moves to oxy-compile, generic over the config type (#4671)
- Depth g0d github rest client moves to oxy-git (#4674)
- Depth g2e oxy-airform re-tiers to t3 (#4677)
- Depth agentic-4 a2 scheduler crud to agentic-runtime, app-function queue to ports (#4672)
- Depth g1 config types leave oxy for a new t1 oxy-config, oxy-llm folded in (#4676)
- Depth g2a oxy-project drops oxy for oxy-config and oxy-platform (#4679)
- Depth g2c oxy-workspace-health drops oxy for oxy-config (#4678)
- Depth g2b oxy-slack drops oxy; slack env names move to the kernel (#4680)
- Depth g2d oxy-custom-apps drops oxy (#4682)
- Depth agentic-4 a3 six type-only callers drop agentic-pipeline (#4675)
- Depth g3 oxy-compile-runtime drops oxy; github token and workspace path move to oxy-git (#4692)
- Depth agentic-4 b0 queued-run sequence and vocabulary to agentic-ports (#4694)
- Depth g4a workspace source ports in oxy-config, implemented by oxy (#4696)
- Depth agentic-4 b1 driver ports in agentic-ports, wired by oxy-server (#4698)
- Depth g4a2 withholds is a read-side secrets gate (#4700)
- Depth agentic-4 b2 headless callers onto the driver ports, with oxy-server's driver seam (#4703)
- Depth g4c app-core and world-model off oxy, onto the workspace ports (#4706)
- Depth agentic-4 b3 queued chat, memory merge and custom-app ask onto the driver ports (#4707)
- Depth g5a workspace-runtime consumers take the narrowest workspace ports (#4708)
- Depth agentic-4 b4 airway leases, schedule fires, preview sample and procedure run onto the driver ports (#4710)
- Depth agentic-4 p2 the airhouse connector moves into agentic-connector (#4712)
- Depth agentic-4 b4b custom-app function runtime and outer mount over the driver ports (#4713)
- Depth agentic-4 b5 agentic-http onto the driver ports (#4715)
- Depth g4b workspace-manager extractors move to oxy (#4720)
- Depth agentic-4 c1 pipeline to t3, agentic target 4 (#4721)
- Depth g5b-1 runtime-host parts, workspace opener and local duckdb ports wired from the composition root (#4723)
- Remove the billing feature, the platform no longer charges through Stripe (#4718)
- Depth g5b-2 workspace-runtime drops oxy, non-agentic depth 5 to 4 (#4724)
- Depth g6 oxy to t2, zero tier lines, max depth 4 (#4727)
- Drop dead crate edges (domain h0a) (#4736)
- Group oxy-custom-apps modules into core, bundles and usage dirs (#4737)
- Api-custom-apps modules grouped into the directories of their CA3 crates (#4739)
- Move custom-apps calls and storage into core and planes (#4742)
- Oxy-shared sheds hex, log, sha2 and serde_arrow (domain k) (#4743)
- Surfaces a-m import from item owners instead of hub shims (domain h0c) (#4744)
- Api-custom-apps imports from item owners instead of hub shims (domain h0c) (#4745)
- Surfaces n-z import from item owners instead of hub shims (domain h0c) (#4747)
- Slack client behind domain ports for cameras, slack and workspace health (domain d) (#4750)
- Tenancy membership port in the kernel (domain k6) (#4748)
- Oxy-shared reports server faults through tracing, dropping its sentry dependency (#4749)
- Omni and looker behind automation ports, adapters in the pipeline (domain d) (#4756)
- Custom-apps bundle checks and planes paths sink into oxy-custom-apps (domain ca2) (#4752)
- Outbound http moves to a kernel leaf crate oxy-http (domain k2) (#4751)
- Custom-apps sandbox locks, event marks and publish attempts sink into oxy-custom-apps (domain ca2) (#4754)
- Delete hub re-export shims nothing uses after h0c (#4753)
- Feature-flags port in the kernel (domain k7) (#4746)
- Oxyerror carries no llm provider type (domain k1) (#4765)
- Custom-apps outbox, sandbox activity, app names and store check sink into oxy-custom-apps (domain ca2) (#4759)
- Camera routes move to a new oxy-api-cameras surface crate (domain d) (#4772)
- Agentic runtime vocabulary into agentic-core (domain r1) (#4767)
- Slack, world-model and workspace-health off platform and observability (domain d) (#4771)
- Llm contract into agentic-core (domain r4) (#4769)
- Unifi behind a camera domain port, adapter in oxy-api-cameras (domain d) (#4774)
- Custom-apps provenance macs and oltp relay marks sink into oxy-custom-apps (domain ca2) (#4761)
- Preagg ledger and blob mirror move into oxy-preagg (domain d, f7a) (#4770)
- Connector contract into agentic-core (domain r3) (#4775)
- Custom-apps flag reads take the kernel feature-flags port and sink into oxy-custom-apps (domain ca2) (#4768)
- Airhouse behind a camera domain port, adapter in oxy-api-cameras (domain d) (#4776)
- Cameras seal device secrets through the kernel port, org secrets behind a port (domain d) (#4779)
- Typed app-state sub-states, api-documents router concrete over runtimeports (domain s1) (#4780)
- Compile-runtime to the adapter tier, surfaces ask through compile host ports (domain s6) (#4783)
- Global driver loops and the seeds out of oxy-server into oxy-commands (domain g-root-a) (#4785)
- Notifications inbox write behind a port, oxy-app-core drops oxy-oltp (domain s2) (#4781)
- Server-authz guards take the platform db from router state (domain d) (#4773)
- Notifications queue, hosts and role reads behind ports (domain s2) (#4782)
- Notifications, widgets and audience move to an oxy-notifications domain crate (domain s2) (#4786)
- Three stateless surfaces return router<()>, lifted at the mount (domain s1) (#4787)
- Seven guarded surfaces concrete over the platform db or unit state (domain s1) (#4790)
- Agentic-semantic io out to agentic-connector, behind domain ports (domain r6) (#4792)
- Run queue port in agentic-core, metric-monitoring enqueues through it (domain r2) (#4789)
- Principal types into the authz kernel, server-authz and identity off oxy-auth (domain s5) (#4791)
- State seam builder; eval, metric-monitoring, previews and github webhook built from appstate (domain s1) (#4797)
- Small surfaces concrete over the platform db, their sub-states or unit state (domain s1) (#4798)
- Notifications queue through the kernel run queue, one adapter wired by oxy-server (domain queue ports) (#4795)
- Agentic-semantic reads rollup manifests through a port, drops oxy-shared (domain r6) (#4796)
- Custom-apps agent piece out of api-custom-apps into oxy-api-custom-apps-agent (domain ca3) (#4794)
- Semantic surface concrete over its own state, built from app state at the mount (domain s1) (#4802)
- Onboarding, sign-in, notifications, workspace meta and config built from app state (domain s1) (#4799)
- Agentic-ports dissolves into agentic-runtime, core and llm; semantic contract into compat (domain r5) (#4800)
- Identity, onboarding and notifications queue delivery through their router state (domain s1) (#4801)
- Api-observability concrete over its observability state, built in state seams (domain s1) (#4803)
- Api-world-model concrete over its own state, built from appstate by the state seams (domain s1) (#4804)
- Custom-apps agent surface over its own sub-states, not appstate (domain s1) (#4809)
- Workers dispatch queued tasks by registered task kind (domain ac0a, part 1 of 2) (#4811)
- Workspace-runtime drops oxy-git, oxy-host-dispatch and oxy-observability behind ports (domain s3 b1) (#4806)
- Oxy-test-utils re-tiered to t3, its migration line leaves the domain backlog (domain t0 prep) (#4821)
- Oxy-config drops chrono-english with its dead relative-date helper (domain t0 prep) (#4815)
- Oxy-config drops indoc for plain prompt literals (domain t0 prep) (#4817)
- Oxy-config drops serde_with for per-field skip_serializing_if (domain t0 prep) (#4818)
- Oxy-config keeps tempfile for tests only, scan_dir guards go opaque (domain t0 prep) (#4819)
- Custom-apps reads runs through a kernel RunStore port; preview_sample to agentic-core (domain r7) (#4814)
- Compile task payload owned by oxy-compile-runtime, stored through the core shim (domain ac0a part 2) (#4825)
- Promote checks out of api-custom-apps into oxy-api-custom-apps-build-checks (domain ca3) (#4813)
- Delete oxy-project, move workspace_creator into oxy-commands (#4816)
- The host's custom task registry is required on every recovery entry point and executor (domain ac0a part 2) (#4826)
- Oxy-config replaces urlencoding with a local percent decoder (domain t0 prep) (#4820)
- Airway task payload owned by agentic-airway, stored through the core shim (domain ac0a part 2) (#4828)
- Move oxy's small non-config items to their owners, delete task_manager (#4822)
- Workspace vocabulary and leaves move below workspace-runtime; tenancy drops it (domain s3 b2) (#4808)
- Workflow step and decision payloads owned by agentic-automation, stored through the core shims (domain ac0a part 2) (#4829)
- Publish vocabulary into oxy-custom-apps (domain ca3 prep) (#4832)
- The four contracts re-tiered to the kernel, 18 domain lines cleared (domain t0) (#4839)
- Custom-apps surface state, concrete routers built in the state seams (domain ca3) (#4841)
- Agentic react loop, run handle and event registry to agentic-core, llm pricing to oxy-shared (domain r7) (#4812)
- Shared request extractors move into a new T1 oxy-workspace-request; workspaces drops workspace-runtime (domain s3) (#4845)
- Oxy-config deletes its dead workspace file readers, two kernel i/o sites gone (domain t0 follow-up) (#4849)
- Workflow payload owned by agentic-automation, stored through the core shim (domain ac0b) (#4846)
- Previews write runs through kernel RunQueue and RunControl ports (domain r7) (#4823)
- Semantic cache contexts and WithLocalDuckDb move into oxy-workspace-request (domain s3) (#4851)
- Analytics talks to models through a kernel LlmChat port, not agentic-llm (domain r7) (#4857)
- Oxy-semantic owns its error type, cutting the oxy-semantic -> oxy-shared kernel edge (domain v3) (#4847)
- Custom-apps publisher and its four ports, a required field of the surface state (domain ca3) (#4844)
- A resumed decider parent continues through the automation completion policy, not the coordinator (domain ac0b) (#4848)
- Run observers are a required value on every runtime state, the global hooks go (domain ac0b) (#4853)
- Oxy's remaining small leaves move to their only users, api-decision stops naming oxy (domain s7) (#4873)
- Custom-apps serve telemetry, availability and pin checks move to their surface (domain ca4) (#4871)
- Oxy's run-output vocabulary moves to a new t1 crate oxy-exec-types, its dead formatters go (domain s7) (#4872)
- The RunLedger port in agentic-core and agentic-runtime's adapter (domain ac0b) (#4861)
- Workspace sql port in oxy-workspace-request, workspace-config off workspace-runtime (domain s3-1) (#4877)
- Oltp writer vocabulary moves to the kernel; custom-apps names it and the ducklake helpers there (domain ca4) (#4880)
- The planes context load moves to its surface; custom-apps drops oxy-oltp (domain ca4) (#4882)
- Run-record writes the orchestrator makes on a task tree move to lifecycle crud, with a schema guard (domain ac1b) (#4889)
- Delete oxy::utils, which nothing uses after domain s7, and the three dependencies only it named (#4883)
- Metric-executor port in oxy-workspace-request, metric-monitoring off workspace-runtime (domain s3-2) (#4884)
- Airform reads the workspace through the oxy-config ports and stops naming oxy, its dead file-duckdb target goes (domain s7-4) (#4895)
- The schema inspector moves to api-workspace-config and connects through the workspace sql port (domain s7 f8 i) (#4893)
- The orchestrator's plain vocabulary moves to agentic-core, re-exported at its old paths (domain ac1a) (#4896)
- Workspace default-branch resolver and repo facts move from app-core into oxy-git (domain s2-b) (#4908)
- The coordinator writes the run record through RunLedger and rings this process through RunWakes (domain ac1b) (#4907)
- The guarded run writes and a child's run half go through the run ledger; run observers to core (domain ac1b) (#4914)
- App-core function seam names the kernel connector, dead revision pin and default-db limiter go (domain s2-a) (#4906)
- Documents and threads open their workspace through their own context ports, off workspace-runtime (domain s3-3a) (#4899)
- Custom-app access is decided at runtime as shipped && allows(AppAccess) (domain ca5-1) (#4900)
- Token-shape tests, SandboxAgent and token sources move to the kernel, caller_parts splits (domain ca5-2a) (#4902)
- Slack and workspace-health build their contexts through their own context ports, off workspace-runtime (domain s3-3b) (#4901)
- Sql rules contract oxy-sql-rules in the kernel, down from airhouse and oxy-shared (domain a1) (#4898)
- Custom-domain session tokens and the oidc key cache move into oxy-auth, the usage count to the surface (domain ca5-2b) (#4903)

### 📚 Documentation

- Install-cli teaches oxyc, the deployment client, and the docs stop teaching oxy start --local (#4486)
- State where authn and authz live in the crate tiers, and keep oxy-identity (#4518)
- Crate tiers record stage C at depth 6 and the kernel's http stepping stone (#4536)
- Close stage C in crate-tiers with the D6 follow-ups, and say why app_lifecycle stays in app-core (#4546)
- Crate-tiers records stage D1 (63 -> 54 lines, depth 6) and folds D2 into stage E (#4554)
- Re-measure the ci runners after a day on the fleet, and correct the ubicloud claim (#4555)
- Design a read-only airhouse path for staff dry runs (#4643)
- Agent context globs resolve from the workspace root, not the agent file's directory (#4642)
- Refresh ownership matrix + CODEOWNERS (weekly) (#4684)
- Update product-context.md from recent changelogs (#4686)
- *(crabbox)* Shorten the README to a guide for engineers (#4824)
- Crabbox skill says which of crabbox's own commands work here and replaces its generic skill (#4854)
- Crate-tiers airconductor lift planned as two T1 crates joined by agentic-core ports (ac1) (#4865)
- Crate-tiers records the five ac1 airconductor lift decisions (#4867)
- *(crabbox)* A getting-started walkthrough for engineers (#4827)
- Crabbox coordinator sign-in no longer lapses; the agent skill knows the coordinator (#4924)

### ⚡ Performance

- Airhouse connector fetches its schema on first use, not per connection (#4755)

### 🧪 Testing

- *(custom-apps)* A Lease Desk example and end-to-end OLTP change stream tests beside a second app (#4485)
- The column-browser judge stops deciding which console page is showing (#4493)
- Parity clarify case asks about "my region", which only the asker can answer (#4533)
- Frontline app-grant test moves to the gate's surface, workspace-runtime drops its custom-apps dev-dependency (#4540)
- Parity eval gets a metric-tree case for both runtimes (#4563)
- Anomaly parity case checks the answer finds june 16, not only the tool call (#4579)
- Airway run-page flow reads a local fixture instead of the live open-meteo api (#4585)
- Airway admin mount test stops before handlers so it no longer deletes shared rows (#4587)
- Previews e2e dry run stops racing the worker sweep on the submit state (#4591)
- Console test-notification and demo-fixture tests stop straddling the clock (#4592)
- Pin boot-job-racing lib tests to serial-db and the no-extractor admin handlers behind their guards (#4593)
- Agentic chat reopen-thread case asserts the url and saved conversation instead of asking the judge (#4603)
- Agentic custom-app console overview asserts a non-zero headline number instead of asking the judge (#4607)
- Agentic custom-app console waits for the release timeline and invocations to settle before asserting (#4628)
- Pin the behaviour of getToolDisplay (#4668)
- *(guards)* The app-events sweep's spawn moved to relay/sweep.rs (#4731)
- Open the lifecycle flow's console from setup, not an llm act (#4881)
- Lifecycle flow counts its one card with an assert, not the judge (#4918)

### ⚙️ Miscellaneous Tasks

- Delete the one-release oxy cli stubs and seed/test aliases now 0.5.162 shipped them (#4487)
- Crate tiers and a dependency-depth ratchet, with the tier and folder rules in backend-architecture (#4488)
- Record crate depth 10 after stage A (#4502)
- Crate layering check gets its own job so a tiers-only edit no longer runs the rust and browser suites (#4506)
- Record crate depth 9 after the 10 -> 9 cuts (#4507)
- Lower the crate depth ratchet to 7 now that both stage B cuts are on main (#4519)
- Crate layering check caps non-agentic depth separately, target 4 (#4557)
- Rust test selection runs every test when the base cannot be checked out, diffed or selected against (#4573)
- Ubicloud out, spot on every ref, tmpfs on the web shape (#4558)
- Oxy-auth says authentication only; app-core one-release re-exports kept until a release ships them (#4632)
- Deal rust tests into ten partitions, and move the oxy binary onto magic cache (#4639)
- Example and demo agents drop fsm-only tuning so they run cleanly on react (#4637)
- Experiment with sccache as a shared per-crate compile cache (#4669)
- Deploy train labels the prod bump PR with its soak verdict, so the merge check can hold it (#4690)
- Crabbox config, scripts and a skill to build and run oxy on a remote EC2 box (#4641)
- Crabbox boxes restore a build cache from S3 and start in 3.5 minutes (#4688)
- Kernel tier holds vocabulary only; third-party deps on t0 crates are allowlisted with a shrinking backlog (#4709)
- Delete the unused oxy-workspace-fs crate (#4738)
- Shrink-only backlog of domain to infra edges in the crate layering check (#4740)
- Monthly dead code cleanup 2026-12-01 (#4726)
- Kernel allowlist settled (domain k4): tokio sync/rt, lru, humantime in base (#4766)
- Review gate runs from a finished review no longer cancel the gate for a new head (#4793)
- Setup-rust-ci retries apt and fails loudly when protoc is missing (#4830)
- Build the macos cli for stable releases only, edge builds ship linux and containers (#4855)
- Warpbuild replaces github-hosted as the runner fallback, and the two trivy jobs become one launch (#4859)
- Claude team plugins down to superpowers and frontend-design, with an install recipe and a missing-plugin check (#4858)
- Release cli build keeps its rust dependency cache again (rust-cache understands cargo's v2 build dir) (#4864)
- Playwright browser cache keyed by runner layout and the install runs on every hit, so warpbuild jobs get chromium (#4868)
- One rust-cache pin for every job, and dependabot bumps the composite actions too (#4866)
- Web-app test env caches the pnpm store keyed by runner layout, so warpbuild jobs reuse it (#4874)
- Fewer runner launches per run, with quick checks in one job, five 8x test partitions and no resolve-matrix launch (#4885)
- Move every RunsOn job to ARC runner scale sets (#4915)
- Rust tests run in ten 8x partitions on arc, the fastest shape measured, and merged jobs give wall-clock reasons (#4921)
- Copybara writes its files under the work directory so the arc docker sidecar can mount them (#4935)
- Release 0.5.163 (#4666)

## [0.5.162] - 2026-11-26

### 🚀 Features

- React agent runtime foundation (agent loop phase 2) (#4242)
- Airway 0.1.66, amazon_ads sp_advertised_product (#4241)
- Sdk 2.30.0, the reference app's desk components and patterns in @oxy-hq/sdk/ui, with format and a theme guard (#4246)
- React analytics pilot pr a, toolset, eval path and bird react arm (#4255)
- React analytics runs on served chats behind the per-org react_runtime flag, with resume and a database read-only backstop (#4269)
- Oxyc migrate-automations, the rust oxy migrate-automations becomes a one-release stub (#4270)
- Oxyc oltp dsn, connect, expose and deprovision; the rust oxy oltp keeps only apply, audit and rotate (#4271)
- Oxyc airhouse rotate-sa over a new admin route, and oxy admin is deleted (#4272)
- Web-app renders react analytics runs as tool calls, with the sql panel and citation markers stripped (#4275)
- Sdk 2.31.0, the desk ui gaps the apps needed when they moved (#4253)
- Oxyc airway run, backfill, coverage, leases and release-lease; oxy airway is deleted (#4274)
- Oxyc oltp status shows the tenant's postgres major and its drift from the default (#4287)
- Table watches ask Airhouse for uncached reads and stop filtering rows by change_type (#4240)
- Oxyc oltp audit and rotate over two new admin routes; the rust oxy oltp audit and rotate are deleted (#4291)
- Oxyc looker test over a new credentials-check route; oxy looker test becomes a one-release stub (#4292)
- Bird eval records whether each query and answer used semantic or raw sql (#4307)
- Oxyc sync over a new databases/sync route; the rust oxy sync becomes a one-release stub (#4293)
- React semantic_only agent key and a semantic-only bird arm (#4314)
- Oxyc compile, the customer template's ci gate compiles the branch on the deployment (#4309)
- Oxyc evals run and wait over new eval-run routes, .test.yml compiled, results document pinned (#4296)
- Authz compile check, the ci service account may check a branch compiles and nothing else (#4308)
- Oxy dev seed | compile | test behind a dev-tools feature, off in release builds (#4315)
- React query tool gives semantic a full json schema with filter ops and their fields (#4317)
- Default anthropic model is claude-sonnet-5-5 (#4331)
- Sdk 2.32.0, phone cards and row attributes for panel tables, subnav headings, phone figure pairs, alert hints (#4337)
- React agents can consult an anthropic advisor model (#4335)
- React memory for the eval harness, notes in the prompt, remember and forget, and a reflection turn (#4346)
- Web-app rail opens on hover or when tabbed into, with each entry's name (#4268)
- React memory eval merges a learning pass's notes when they overflow the prompt (#4352)
- The reviewer is told what a change did to the code's shape (#4379)
- React memory for served chats, per-user notes in platform postgres behind the react_memory flag (#4382)
- Sidebar opens and closes from a toggle and pushes the page, in the web-app and every OxyShell app (#4386)
- React memory merges a served user's notes in a queued task when a chat leaves them overflowing the prompt (#4390)
- Web-app home, rail, top bar and notifications panel take the reference design for everyone (#4385)
- A weekly loop that simplifies one function at a time (#4395)
- React_runtime flag alone puts a served chat on react, and an agent react cannot serve stays on the fsm (#4407)
- React queries an airhouse_managed database over a read-only credential airhouse confirmed, so a react chat can run on airhouse (#4413)
- Oxyc oltp apply over a new admin route; oxy oltp apply is deleted (#4417)
- Oxyc run over the deployed run routes; oxy run becomes a one-release stub (#4418)
- Oxyc agentic run, list, events, answer, cancel, inspect and status; oxy agentic becomes a one-release stub (#4419)
- Oxyc validate resolves refs and checks views and topics; oxy validate becomes a one-release stub (#4420)
- Capture every change to an app's declared OLTP tables, signed and guarded (#4423)
- Sdk 2.35.0, parent tabs and panel pass data attributes through (#4422)
- Admin custom apps, orgs and apps become a Finder column browser (#4433)
- Custom-app templates start on @oxy-hq/sdk/ui and fail on a copied piece (#4251)
- Oxygen drops the ⌘K ask shortcut, chat flows move to the chat page (#4436)
- Notifications, operator notices separate from everyone's (#4435)
- *(custom-apps)* Relay the OLTP change stream to Airhouse (#4438)
- An org has one workspace as a rule of the table (do not merge until the data moves) (#4208)
- Admin data flow page across sources, pipelines, stores and custom apps (#4445)
- React stores each query result for 30 days and the answer shows it as a paged, server-sorted table (#4431)
- React analytics chart tool draws a stored result as the query returned it (#4454)
- Admin data flow folds big groups, filters, animates, and draws app-to-app calls and events (#4455)
- *(custom-apps)* Baselines and a current-state view for the OLTP change stream (#4457)
- *(custom-apps)* Generation bumps on a detected restore, drift repair and resync for the OLTP change stream (#4461)

### 🐛 Bug Fixes

- Custom app send identity review: retry a blip, refuse a delay past the token, one access door (#4238)
- Airhouse pool bounds its process connections, retires credentials early, retries 53300 (#4239)
- Anthropic strict tools close object schemas so the react ask_user tool stops 400ing every request (#4256)
- Postgres connector reads its own temp table columns, not another session's (#4279)
- Sdk 2.31.1, copy check skips plain aliases, no repeated trend ticks, stat tips tap on a phone (#4297)
- Semantic queries, bump airlayer to the fan-out filter fix (#4281)
- Agentic-runtime heartbeat no longer cancels a claim that stamped its own terminal status (#4289)
- Just seed-target finds warm checkouts under the cargo 1.100 build layout (#4290)
- Agentic-connector postgres tests fail instead of skipping under OXY_TEST_REQUIRE_POSTGRES (#4313)
- Scheduled runs commit their run row and queue row in one transaction (#4319)
- Bird debit total_consumption sums in double precision (#4320)
- Connector mysql test helpers honour OXY_TEST_REQUIRE_MYSQL (#4316)
- Llm pricing tables use current claude list prices (#4333)
- The metrics-report and hotspots just recipes were never run (#4378)
- Eval memory merge flushes each record so a merge is never lost (#4383)
- Production error surfaced by weekly Sentry triage (#4366)
- Web-app sidebar and notifications panel ease on the motion tokens (#4401)
- Auth, a refused credential answers 401 without filing a Sentry issue (#4402)
- The code-health loop can open its PR, and names it after the work it did (#4408)
- Airhouse tests stop racing on the shared duckdb extension directory (#4421)
- Oxyc checks run names the dead-letter behind a failed check (#4410)
- Auth, the refusal log moves to a free function and the stale comments catch up (#4404)
- Custom apps, a dead-lettered check names the attempt to go read (#4416)
- Attach capture triggers as the table's owner, and close the design's last review findings (#4427)
- Two mis-levelled production errors from the 2026-11-23 Sentry triage (#4437)
- Handler_spawns admits the oltp change-relay executor and its two fleet-claimed sweeps (main red since #4438) (#4440)
- Ci, never cancel main's cache-writing Rust jobs (#4442)
- *(oltp)* Build capture images as a role with no privileges, so an app's cast to json can't run as the store owner (#4460)
- *(custom-apps)* The OLTP change relay lifts a writer's target hold once its app's Airhouse exists (#4476)

### 💼 Other

- Decompose bl2, oxy-app drops the dependencies the drivers took with them (#4388)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 1 directory with 18 updates (#4399)
- Delete oxy-app-dylib and just dev-backend-dyn, the dynamic-linking dev loop (#4411)
- *(deps)* Bump the prod-npm-minor-dependencies group across 1 directory with 21 updates (#4405)
- *(deps)* Bump Swatinem/rust-cache from f0d9c3887740aee45f6153b24b3a6b815192ec16 to eedcf2fb1c22f010a0eb66b92f378c110977f266 (#4230)
- *(deps)* Bump actions/download-artifact from 8.0.1 to 8.0.2 (#4231)
- Bump javascript dependencies to latest (#4467)
- *(deps)* Bump docker/login-action from 4.6.0 to 4.8.0 (#4462)
- *(deps)* Bump sigstore/cosign-installer from 4.1.2 to 4.1.3 (#4463)
- Bump rust dependencies to latest (#4469)

### 🚜 Refactor

- Delete the agentic-builder crate (agent loop phase 0) (#4229)
- Admin split pr 7, internal jobs move to a new oxy-api-admin crate (#4243)
- Admin split, the platform audit section moves to oxy-api-admin (#4245)
- Admin split pr 8a, usage reporting logic moves down to a new oxy-usage-report crate (#4244)
- Admin split, the app admins grant section moves to oxy-api-admin (#4248)
- Admin split pr 8b, the usage report surface moves to a new oxy-api-billing crate (#4249)
- Admin split, the assume-role routes move to oxy-api-admin on the api seam (#4252)
- Preagg runtime's domain half moves out of oxy-app into a new oxy-preagg crate (#4257)
- Move oxy test into oxy-api-eval as its own cli-shim owner (s10, pr 1 of 2) (#4258)
- Admin split pr 9, the billing surface moves to oxy-api-billing (#4259)
- Preagg post-promote nudge moves out of oxy-app into oxy-preagg::promote (#4260)
- Preagg pr 3, the cycle's body moves down into oxy-preagg::cycle (#4261)
- Feature-flag runtime's domain half moves out of oxy-app into a new oxy-feature-flags crate (#4262)
- Eval pr 2, the eval engine moves out of oxy-app into oxy-api-eval (#4263)
- Feature flags, every reader imports oxy-feature-flags directly and the oxy-app re-exports go (#4273)
- Feature-flag routes leave oxy-app for oxy-api-admin, an admin section plus the org read on the api seam (#4278)
- Web-app rename the Oxygen Factory surface to Oxygen Nexus in copy (#4267)
- Admin split, the routing manifest leaves oxy-app for oxy-api-admin as an admin section (#4285)
- Oxy::theme moves down to oxy-shared, re-exported at oxy::theme (#4294)
- Preagg manifest write lock moves down to oxy-preagg (#4295)
- Oxy-compile-runtime, the compile leaves (git, config gate, oltp, maintenance) move down out of oxy-app (#4300)
- Decompose an1, insights delivery leaves oxy-app (enqueue to oxy-metric-monitoring, executor to the surface) (#4301)
- Decompose ts1, the in-source db test harness moves to oxy-test-utils::db (#4302)
- Decompose i1, the oauth connect flow (integrations/) moves to oxy-api-workspace-config (#4312)
- Decompose c0, the compile enqueue moves out of the workspace middleware into compile_reconcile (#4310)
- Decompose up1, observability_boot, metrics_server and admission move up into oxy-server (#4305)
- Workspace runtime leaves move out of oxy-app into a new oxy-workspace-runtime crate (#4304)
- Decompose snt, the custom-app sentry surface tag moves down to oxy-telemetry::sentry_surface (#4311)
- Decompose b1, the billing gate moves down from oxy-app into oxy-billing (#4303)
- Decompose g1, oxy-app's session plumbing moves down to oxy-app-core::session (#4306)
- Decompose c2, compile_request moves down into oxy-compile-runtime as request (#4323)
- Move automation run row state machine into oxy-custom-apps (#4324)
- Decompose b2, billing's past-due dispatcher moves into oxy-api-billing (#4326)
- Decompose g2, the request guards and assume-role's authority move down to oxy-app-core (#4327)
- Decompose c3, compile_reconcile moves down into oxy-compile-runtime as reconcile (#4328)
- Decompose p1, the previews rows and the custom-app preview settle move down into a new oxy-previews crate (#4329)
- Project_ctx's connector half, sql_exec, sql_http and preagg_workspace move into oxy-workspace-runtime (#4325)
- Three legacy-term platform guards move into oxy-server-authz (#4334)
- Decompose g3, pod placement and the task-router listener move down to oxy-app-core (#4332)
- Decompose c4, the compile worker moves down to oxy-compile-runtime (#4339)
- Decompose up2, worker runtime, health, metrics and shared_state_check move up into oxy-server (#4340)
- Decompose w2, metric_tree_runner, metric_tree_exec and scan_source move into oxy-workspace-runtime (#4338)
- Decompose p2, the preview read-only table moves down to oxy-previews (#4342)
- Decompose w3, the preview connector and its duckdb double move down to oxy-workspace-runtime (#4341)
- Oxy-app project_ctx, compile_dispatcher and preagg_executor move to oxy-workspace-runtime (#4344)
- Decompose w5, the preview platform and its run resolver move down to oxy-workspace-runtime (#4348)
- Decompose w6a, custom_apps_gates and semantic_boundary move down to oxy-workspace-runtime (#4349)
- Decompose w7, the workspace middleware and factory-access gate move down to oxy-workspace-runtime (#4350)
- Decompose w6b, queued_analytics and recovery's ctx builders move down to oxy-workspace-runtime (#4351)
- Decompose r1 s11, oxy-server imports from the lower crates instead of oxy-app (#4353)
- Decompose r1 s4, api-world-model imports from the lower crates instead of oxy-app (#4354)
- Decompose r1 s5, api-metric-monitoring and api-experiment import from the lower crates instead of oxy-app (#4355)
- Decompose r1 s6, api-identity and api-frontline import from the lower crates instead of oxy-app (#4356)
- Decompose r0, the router seams and bare_app_state move down to oxy-app-core (#4357)
- Decompose r1 s3, api-tenancy imports from the lower crates instead of oxy-app (#4358)
- Decompose r1 s9, admin, airway, billing, observability import from the lower crates instead of oxy-app (#4359)
- Decompose r1 s10, documents, github, operating-graph import from the lower crates instead of oxy-app (#4360)
- Decompose r1 s2, api-previews import from the lower crates instead of oxy-app (#4361)
- Decompose r1 s8, workspaces, workspace-config, semantic, automations import from lower crates not oxy-app (#4362)
- Decompose r1 s1, api-custom-apps imports from the lower crates instead of oxy-app (#4363)
- Decompose r1 s7, five small surfaces import from the lower crates instead of oxy-app (#4364)
- Decompose r1 s11 phase 2, oxy-server repoints the bare_app_state imports (#4367)
- Decompose r1 s4 phase 2, api-world-model drops oxy-app (#4368)
- Decompose r1 s3 phase 2, api-tenancy moves oxy-app to dev-dependencies (#4369)
- Decompose r1 s2 phase 2, api-previews drops oxy-app (#4370)
- Decompose r1 s1 phase 2, api-custom-apps repoints the seam imports (#4371)
- Decompose r1 s10 phase 2, github drops oxy-app, documents and operating-graph move it to dev-dependencies (#4372)
- Decompose r1 s9 phase 2, admin, billing, observability drop oxy-app; airway moves it to dev-dependencies (#4373)
- Decompose r1 s8 phase 2, workspaces, semantic, automations drop oxy-app; workspace-config makes it a dev-dep (#4374)
- Decompose r1 s7 phase 2, threads, workspace-health, eval, slack and notifications drop oxy-app (#4375)
- Decompose r1 s6 phase 2, api-identity and api-frontline move oxy-app to dev-dependencies (#4376)
- Decompose r1 s5 phase 2, api-metric-monitoring drops oxy-app and api-experiment moves it to dev-dependencies (#4377)
- Decompose r1 s12, delete the dead oxy_app::surface entries and shims, docs record who still depends on oxy-app (#4381)
- Decompose bl-w, serve spawns the background loops instead of api_router at boot (#4384)
- Decompose bl1, the background drivers move up into oxy-server (#4387)
- Decompose rc, the route catalog types move into oxy-route-catalog (#4391)
- Decompose ag, app grant scope's tables and serve_tree_refuses move into oxy-custom-apps (#4392)
- Decompose lt, oxy-server gets a lib target behind a thin main (#4394)
- Decompose tr, the route-role tests move up into oxy-server so five crates drop oxy-app (#4393)
- Decompose rt, route-catalog's router tests move up into oxy-server (#4400)
- Decompose lift, router assembly moves up into oxy-server (#4406)
- Decompose shm, oxy-app deletes the shims and re-exports nothing uses (#4412)
- Decompose sd, the seeds move up into oxy-server and api-custom-apps drops oxy-app (#4415)
- Delete oxy-app rpt, oxy-server imports the lower crates instead of oxy-app's re-exports (#4424)
- Delete oxy-app t-small, four test files move to the crates they test (#4425)
- Delete oxy-app har, the shared test harness moves to crates/test-utils/harness (#4426)
- Web-app settings is a route, grouped by the job it does (#4434)
- Delete oxy-app r-a, a workspace-runtime integration group takes the airhouse tests (#4428)
- Delete oxy-app grd, workspace-wide guard tests move to a test-only oxy-guards crate (#4429)
- Delete oxy-app cli, the oxy cli moves up into oxy-server (#4452)
- Delete oxy-app bid, build identity stamp moves up into oxy-server (#4456)
- Delete oxy-app, the crate is gone (#4459)
- React query rows carry a 10-row preview; web, mobile and sdk read the stored result (#4458)
- Telemetry sentry layer onto sentry-tracing's per-surface layers (#4471)

### 📚 Documentation

- Oxy-custom-apps skill, the desk ui comes from @oxy-hq/sdk/ui and is never copied (#4247)
- Bird react vs fsm report, react answers 83.3% against the fsm's 44.4% (#4264)
- Oxy-roadmap skill, a series of prs picks one line up front and cites it only once it is at the pr head (#4277)
- Bird react re-run on the pr b build, 135/162 again (#4280)
- Oxy-custom-apps skill, sdk 2.31.0 ui capabilities, decisions 81-93 and the no-copy guard (#4282)
- Domain-boundaries, the remaining oxy-app decompose plan in eight waves (#4298)
- Agent engine runtime, per-user memory design and phase 3 marked done (#4345)
- Update product-context.md from recent changelogs (#4397)
- Design an OLTP change stream so an app writes a record once and Airhouse gets its history (#4321)
- Refresh ownership matrix + CODEOWNERS (weekly) (#4396)
- Deploy pipeline doc is a third shorter and says nothing watches prod after a human merge (#4439)
- Ci, cut the duplicated and self-referential comments (#4441)
- Workspace-runtime claude.md carries the agentic wiring rules deleted with oxy-app (#4466)
- Record why the slim runner gate is off, and that speed was not the reason (#4480)

### ⚡ Performance

- Web-app serves 14 MiB of brotli-precompressed assets, not 83 MiB uncompressed (#4389)
- Route-catalog rebuilds only when a route file changes, not on every oxy-server edit (#4414)
- Ci, decide the swap top-up on RAM instead of on the host (#4443)
- Ci, run MySQL as a service instead of a mid-run testcontainer (#4444)
- The OLTP change relay's drift check reads a production build's manifest once a build (#4477)

### 🧪 Testing

- Oxyc main.test.ts sizes its timeout for back-to-back cli spawns, and bounds each spawn (#4276)
- Oxyc binary-driven suites survive a loaded machine, and a timed-out case no longer leaks into the next (#4283)
- Recovery procedure-run test seeds atomically and joins serial-db with the api_router writers (#4318)
- Delete oxy-app r-c, oltp integration tests move to workspace-runtime (#4450)
- Delete oxy-app r-b, compile cluster integration tests move to workspace-runtime (#4451)
- Delete oxy-app r-d, remaining platform and authz integration tests move to workspace-runtime (#4453)
- Recenter the agentic browser suite on custom apps and the data pipeline (#4479)

### ⚙️ Miscellaneous Tasks

- Oxy cli, delete the dead commands (build, cameras sweep-logs, admin seed-global-run, intent) (#4265)
- Oxy cli, delete the dead clean.rs and replace gen-config-schema with just gen-schemas (#4266)
- Delete the traces clusters page and its route, unfed since oxy intent was deleted (#4284)
- Decompose follow-up tidy, dead backfill helper and stale pointers (#4286)
- Sdk sources stop naming private crates paths, with a guard test (#4288)
- Oxy-app delete the dead server/service formatters, api_key and project modules (#4299)
- Check the crate layering rules from cargo metadata (#4322)
- Install big-code-analysis pinned, and measure this repo with it (#4330)
- Web-app drops the old home's code, now that direction A is the only home (#4432)
- Gate the four heavy Rust jobs' runner behind a repository variable (#4430)
- Delete oxy-app z0, dead cli render and agent instructions template (#4449)
- Try sccache on the test archive job through runson magic cache (#4470)
- Hand the nextest archive between jobs through the cache, not artifacts (#4468)
- Gate the six light jobs on a slim runner variable (#4473)
- Replace warpbuild with ubicloud, and document which runner a job gets (#4481)
- Run the rust jobs on-demand for pull requests and on spot for main (#4482)
- Release 0.5.162 (#4380)

## [0.5.161] - 2026-11-19

### 🚀 Features

- Oxyc works with a cloud network secret via OXY_TOKEN=from-proxy (#4061)
- Pin airway 0.1.63 — NetSuite pipelines can opt into item_locations (#4086)
- Factory files tree on headless-tree with filter and keyboard navigation (#4101)
- Oxy_ide_forwards_total counts what the fleet still relays to the ide pod (#4107)
- A new org gets no workspace until its repository is connected (#4108)
- Share one workspace secret with many custom apps, and rework settings secrets around it (#4114)
- Compile from git always, retire the compile_reconcile gate (#4138)
- Apps-first is the only experience, remove the apps_first_experience flag (#4139)
- One kind of API credential, and the secrets and token pages people actually use (#4143)
- Admin observability, per-org cost to serve and app performance (#4142)
- Airway sp_api fee preview resource and wider orders re-read (airway 0.1.64) (#4158)
- Compile stores revisions by content, checks the semantic model, and keeps serving caches warm (#4151)
- Admin observability, the fleet ranked by cost to serve on a map of cost against work (#4161)
- Admin console, regrouped by question, broken things grouped by cause, and four duplicate surfaces folded in (#4164)
- Custom app console, names the environment it acts on and scopes functions and secrets to it (#4165)
- The reference app's design as the sdk theme, read by the shell and phone kit (#3942)
- Custom app function input and output schemas, generated from TypeScript and checked by the console (#4169)
- Time every publish stage, record failed publishes, and show both in the console (#4171)
- Custom app console, an app-wide invocation explorer, a schedules panel and a checks panel (#4170)
- Custom app console app map, what starts each function and what its recent runs touched (#4172)
- *(custom-apps)* A promoting publish meets production's blockers, plus an optional second-person rule (#4173)
- Custom app console, a read-only browser of an app's own OLTP data (#4175)
- Sdk overlays blur the page behind them, and the shell's ask is a secondary button (#4180)
- Android app redesign: icon tab bar, ask as a tab, home, inbox, settings and full-screen apps (#4190)
- Android appearance setting: system, light or dark, in step with the web's (#4191)
- *(custom-apps)* The event trigger and a per-environment events switch (#4174)
- *(custom-apps)* App events — publish, relay, gate, retention, SDK and CLI (behind the app_events flag) (#4176)
- *(custom-apps)* App event delivery — listener attempts, retries and dead letters (behind the app_events flag) (#4187)
- Web-app addresses name the org, not the workspace (#4197)
- *(admin)* App console in pages with an Events view; admin pages lead with numbers (#4199)
- *(admin)* Detail pages lead with numbers; staff access table fits (#4201)
- *(admin)* The airway page is one table of source kinds, edited in place (#4202)
- *(admin)* App activity leads with numbers; settings and factory say less (#4211)
- Reviewer incident checklist, merge-base rules and step-back; eval stage recall; revert and verification guardrails (#4207)
- Oxyc tokens create --org-service-account mints an org service account token through a browser approval (#4218)
- Web-app settings puts every api token on one page and secrets under organization, creating a token from a secret (#4222)
- App events phase 2, table changes as events (#4214)
- Airway amazon_ads source, sp_search_term and sp_placement (airway 0.1.65) (#4221)
- App events phase 3, apps call each other's functions (#4216)
- App events hardening — host-signed outbox rows, own-branch sandboxes, batched replay check (#4219)
- Bird mini-dev eval harness and fsm baseline (#4204)
- Oxyc init-ci creates its service account and trust policy through one org admin's browser approval (#4225)
- A custom app acts in oxygen with an org admin's approval, never a stored key (#4227)
- Trusted access from any registered OIDC issuer, so services outside Oxygen (ferret on ECS) call it with no stored key (#4224)

### 🐛 Bug Fixes

- Sdk phone sheet keeps the scroll position, landscape rail meets 44px, rowless reads stop crashing apps (#4070)
- Biome 2.6 config migration and the dbt models separator it caught (#4073)
- Release build — oxy-workspace-health raises the recursion limit (#4075)
- Worker re-resolves the promoted revision instead of serving a stale one (#4068)
- Oxyc -q keeps jq's exit status when jq exits before reading its input (#4076)
- Compile status waits for a failed compile's reason before reporting it (#4100)
- Codeowners drops the create-workspace row #4006 left behind (#4096)
- Factory entry opens without a flash and the factory top bar switches workspaces (#4109)
- Oxyc device login keeps waiting, and its link is the one step to approve (#4115)
- Email preview never opens a browser tab under nextest, at most one per 10s on a dev box (#4145)
- Worker fleet runs the custom-app storage sweeper and other singleton-gated jobs (#4150)
- Dev portal sql execution logs no raw sql and keeps only its shape in sentry (#4154)
- Worker stranded tick resumes chat runs orphaned by a dead serve replica (#4152)
- Claude agents sign in to deployments instead of stalling at the login page (#4159)
- Production error surfaced by weekly Sentry triage (#4135)
- Stranded working-copy compiles no longer block commit compiles, and cancel closes them (INC-164) (#4166)
- Sdk phone kit, section titles line up, segments and card figures fit at 320 (#4183)
- Android app icon is the oxygen logo, as on ios (#4181)
- Sdk phone tab bar marks the current tab in the accent blue, and side panels run the whole window (#4189)
- Oxyc publish re-embeds an edited event schema into a --dir bundle published before (#4192)
- Custom-app functions on a workspace with a file database run on a replica when no Factory is configured (#4195)
- *(admin)* Observability compares cost with the prior window only against a real baseline (#4203)
- Sdk phone drawer's appearance control is one row with an icon switch (#4206)
- *(admin)* Observability writes a cost under $0.0001 as <$0.0001, not $0.0000 (#4209)
- A file database never decides where its workspace's calls run, and never answers 5xx (#4205)
- Anthropic strict schemas drop unsupported constraints (#4220)
- An unknown queued function trigger fails closed, and the readers for app calls (#4212)
- A function's table on is accepted and inert, so older pods keep the rest of its entry (#4213)
- Custom apps known gaps: deletion audits and purges usage facts, call cycles refused, ctx.tx loop guard (#4235)
- Custom app sends are delivered as the person who sent them, their credential re-read at delivery (#4237)

### 💼 Other

- *(deps)* Bump taiki-e/install-action from 2.87.31 to 2.90.3 (#4079)
- *(deps)* Bump softprops/action-gh-release from 3.0.3 to 3.0.4 (#4078)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 1 directory with 11 updates (#4080)

### 🚜 Refactor

- Api-source-upload becomes api-airway and takes the airway-pipelines reads (#4074)
- Airway's staff section, boot and CLI move into api-airway (#4077)
- Slack's shared half moves down into a new oxy-slack crate (#4085)
- Slack's bot and routes move out of oxy-app into oxy-api-slack (#4089)
- The world-model app's feed, foot traffic, competitors and llm proxy move into oxy-api-world-model (#4091)
- The world model graph and cohort cores move down into oxy-world-model (#4092)
- The world model graph and cohort ide handlers move into oxy-api-world-model (#4093)
- The token lifecycle audit moves down into a new oxy-identity domain crate (#4094)
- Remove the in-product IDE (factory retirement phase 5) (#4006)
- Identity tokens leave oxy-app for the oxy-api-identity surface crate (#4098)
- The request-scoped write hold moves down into oxy-app-core as write_hold (#4104)
- Fleet serves the last factory-pinned reads; drop onboarding reset and config.yml writers (#4102)
- The world model's customer-app twins move into oxy-api-world-model (#4105)
- Lift the custom-app query data plane into oxy-api-custom-apps (#4111)
- Lift the custom-app agent ask into oxy-api-custom-apps (#4113)
- Lift the custom-app agent-run stream into oxy-api-custom-apps (#4119)
- Fleet retirement step B, the last ide-only routes moved to the fleet or deleted (#4117)
- Lift the custom-app automation run into oxy-api-custom-apps (#4121)
- Backfill runs as a queued task and github import clones nothing, so no route needs the ide (#4118)
- Lift the custom-app metric-tree twins into oxy-api-custom-apps (#4122)
- Previews' run queue becomes previews::queue, below the lift line (#4124)
- Sign-in and the user routes move out of oxy-app into oxy-api-identity (#4126)
- The operating graph and work items move out of oxy-app into oxy-api-operating-graph (#4123)
- Workspace previews' upper half moves out of oxy-app into oxy-api-previews (#4125)
- The metric monitoring surface moves out of oxy-app into oxy-api-metric-monitoring (#4127)
- The observability console moves out of oxy-app into oxy-api-observability (#4129)
- Video, schedules, database and secrets move out of oxy-app into api-* surface crates (#4130)
- Github and toast webhook receivers move out of oxy-app into api-* surface crates (#4131)
- Core routes wave a, the leaf modules left in oxy-app's server/api move out (#4132)
- Core routes wave b, threads and chat move to oxy-api-threads (#4133)
- Core routes wave c, workspaces move to oxy-api-workspaces (#4140)
- Wave d1, the semantic surface's shared logic moves below its handlers (#4149)
- Core routes wave d2, the semantic surface moves to oxy-api-semantic (#4155)
- Admin split pr 1, three staff sections leave oxy-app for their context surfaces (#4156)
- Admin split pr 2, partner registry to tenancy and ci publish tokens to custom apps (#4160)
- Admin split pr 3, staff console helpers move down out of oxy-app (#4177)
- Admin split pr 4, oltp and airhouse provisioning fences move to tenancy (#4184)
- Admin split pr 5, the user directory moves to identity (#4194)
- Web-app route builder drops the ignored workspace id (#4215)
- Admin split pr 6, an admin nest seam and the compile console to previews (#4226)

### 📚 Documentation

- Record why SDK Publish cannot deprecate a version (#4084)
- Oxy-custom-apps skill says how to share the cloud setup with a team (#4088)
- Oxy-app cold-check baseline corrected to the quiet-machine numbers (#4090)
- Internal-docs drops 24 docs that restated what the code, CI config or a living doc already says (#4095)
- Staff admin console proposal, one tenant hub and the back office out of the IDE (#4116)
- The roadmap's chat-resume line is landed, and its kill switch is gone (#4157)
- Refresh ownership matrix + CODEOWNERS (weekly) (#4146)
- Agent engine/runtime design to replace the analytics fsm (#4179)
- Custom-apps skill, desk side panels are modal and full height, and data marks keep their shapes (#4182)
- Org versus workspace grain — production read (Q1–Q5) and the step-4 migration plan (#4198)
- Grain memo step 4 — dev and staging extras, and the index PR's fixtures (#4210)
- Custom apps architecture map, current code paths and roadmap re-read (#4188)
- Proposal for a custom-app function calling oxygen in-process as the app, with no stored key (#4217)
- Custom apps architecture states host-signed outbox rows and sandbox own-branch events (#4228)

### 🧪 Testing

- Oxy-app-core TTL cache tests leave room for a loaded runner (#4103)
- Sandbox token refusal covers the promotion-rule write, so main is green again (#4185)
- Unbounded alloc loop cases give the heap limit a timeout that cannot win the race (#4236)

### ⚙️ Miscellaneous Tasks

- Reconcile builder knowledge cards with sdk/cli/skills (#4043)
- Job summaries report image sizes, tags, test failures and findings instead of noise (#4099)
- Roadmap status takes the trailer as the citation, so PRs stop conflicting on the roadmap doc (#4110)
- Remove the queued_chat_and_workflow_starts kill switch (#4136)
- Deploy train prod bump PR links the oxygen-internal compare diff (#4141)
- Rust test partitions run in half the time, postgres without fsync and cameras off serial-db (#4148)
- Entity crate tests run in ci, and the 21 entities typed_column_guard flagged carry sea_orm::model (#4162)
- Code review drops emoji ratings and posts one-click suggestions (#4153)
- Migration crate unit tests run in ci, no longer hidden by the default nextest filter (#4163)
- Reconcile builder knowledge cards with sdk/cli/skills (#4087)
- Just up runs one stack per checkout, any number per machine, over a shared data layer (#4167)
- Code review records tokens per pass, stops re-running lenses on old lines, staggers lens starts (#4168)
- Reconcile builder knowledge cards with sdk/cli/skills (#4178)
- Upgrade rust version
- Install rust 1.100.0 in CI so clippy exists for the pinned toolchain (#4196)
- Release 0.5.161 (#4137)

## [0.5.160] - 2026-11-11

### 🚀 Features

- Policy-engine phase 2 — policies read from postgres through the op, and a duckdb sync to parquet (#3949)
- Home page v3 behind its own home_v3 flag (#3964)
- Netsuite pipelines accept transaction_custom_fields and pass them to airway (#3941)
- Per-org feature flag targeting and A/B splits (#3963)
- Oxygen and custom apps on a phone: shell fixes and a phone kit in the sdk (sdk 2.27.0) (#3947)
- Oxyc workspace clone opens a workspace's repository in your own editor (#4001)
- Service tokens, a platform credential configured as code for ferret (#4007)
- An ide_retired flag hides the IDE and points at the repository (#4002)
- Oxyc bootstrap, and the plan for 10 then 100 customers (#3979)
- Compile warns on classic .agent.yml agents and on agent_ref targets that name one (#4021)
- Oxy migrate-agents translates classic agents to .agentic.yml (#4027)
- Finished runs are deleted after 90 days, a chat thread only once all of it is idle (#4026)
- The compiler refuses classic agents behind a rollout flag (#4034)
- Oltp grant audit refuses and reports privileges outside a role's schema (#4042)
- Custom-app ask can wait for its answer instead of streaming it (#4040)
- Airhouse broker marks shared-pool credentials with the shared_session claim (#4047)
- One workspace per org; the github import connects the org's workspace (#4050)
- Sdk useAskAgent and oxyc ask return an agent's answer in one call (sdk 2.28.0) (#4046)
- Custom-app invocations readable by slug behind the logs gate (#4055)
- Oxyc login prints a URL and code where no browser can reach, and --no-wait returns it (#4059)
- Oxyc -q works with no jq binary by embedding jq (jq-wasm) (#4060)

### 🐛 Bug Fixes

- Custom-app route call settles cancelled when its caller hangs up (#3952)
- Factory gate lets plain members read a custom app's live feed and weather (#3968)
- Production error surfaced by weekly Sentry triage (#3654)
- Ask oxygen dock focuses its composer on every open (#3971)
- Custom-app publish limits, coded rollback 404s and unambiguous activity attribution (#3973)
- Agentic shutdown no longer relabels finished recovered runs as failed (#3982)
- Sdk phone sheets keep back inside the app under the platform runtime (#3977)
- Production error surfaced by weekly Sentry triage (#3998)
- Rate limits are shared across replicas, and per-process state is written down (#3989)
- Spawn and env-read guards follow the experiment and emails crate moves (#4000)
- Sdk phone kit controls are at least 44px to tap (#3996)
- The configuration inventory lists the periodic driver's tick batch variable (#4004)
- Custom-app functions set --no-turboshaft-loop-unrolling so optimised allocating loops stop (#4009)
- Service-token list is read through the boot config (#4011)
- Custom apps' external API queries with ?branch= reached the ide without their prefix and got 405 (#4013)
- Test containers are pinned by name and label, and test databases clean up after themselves (#4008)
- Custom-app broker counts a host call still queued when the isolate finishes (#4014)
- Workspace health agent probe reads the agent from the compiled revision, not a file the fleet pod lacks (#4015)
- Airhouse parquet uploads failed on pods because duckdb's parquet reader was downloaded, not linked (#4016)
- Health agent probe reports an agent definition that does not parse as broken, not unavailable (#4017)
- Agentic agent loader refuses an agent id that reads outside the workspace (#4018)
- The airhouse read pool keys on role, not on every user (#3984)
- Agent lookup reads the compiled row by path, and a failed read is retryable (#4022)
- Connector errors no longer carry credentials into user-visible text (#4024)
- The preview context states its working root, so the trait-override guard passes on main (#4030)
- Policy engine sets --no-turboshaft-loop-unrolling so a runaway decide can be terminated (#4031)
- Airhouse pooled connections refuse statements that change shared session state (#4037)
- Classic-agent compile refusal goes back behind its rollout flag (#4044)
- Sdk phone back closes today and ask; ask covers a phone's screen; opt-in tab bar entry (#4052)
- Health check "run now" enqueues the eval instead of running it in the handler (#4049)
- Oxyc logs reads <org>/<app> without walking the staff app registry (#4053)
- Published packages stop carrying paths into a private repository (#4067)
- A jq binary that cannot be spawned falls back to the embedded engine (#4072)

### 💼 Other

- Bump @oxy-hq/cli to 0.12.1 and check the tarball's contents in CI (#4069)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 1 directory with 22 updates (#3959)

### 🚜 Refactor

- Orchestrator dead code — per-node retry/fallback, circuit breaker, global claim, stuck-run sweeper (#3950)
- Emails moves into oxy-app-core as a module (#3980)
- Experiment and simulation leave oxy-app for the oxy-api-experiment surface (#3988)
- One shared http client, and the map of the duplicated infrastructure clients (#3993)
- Delete the retired data-app and workflow-yml remnants, and the legacy removal plan (#3991)
- One configuration inventory, a typed boot config, and rollout gates that expire (#3995)
- Queued chat by default and a guard against spawns in handlers (#3986)
- Drop the dead legacy tables, and the schema hygiene plan (#3992)
- Remove the ide tests and modeling surfaces (factory retirement, phase 5 first cut) (#3987)
- Frontline grants and admin move into api-frontline (#3983)
- Metric-tree grouping, baseline and inputs logic moves into oxy-metric-monitoring (#3981)
- Every agent run takes a ref, never a path (#4028)
- Metric-tree scenario, projection and series logic moves into oxy-metric-monitoring (#4025)
- Delete classic-agent residue and make the compile refusal unconditional (#4035)
- Retire policy-engine prototype; functions see their build id (#4041)
- Notifications move out of oxy-app into api-notifications (#4038)
- Extract workspace health into oxy-workspace-health and oxy-api-workspace-health (#4054)
- Oxy's argument parser moves into oxy-cli-shim; doc records the no-oxy-app end state (#4056)
- Serve, start and worker move up into oxy-server; oxy-app exposes them through host (#4057)

### 📚 Documentation

- Every pr carries a demo section, in the template and claude.md (#3966)
- Oxy-app takes no new context (S8), with a guard test and the measured build cost of its size (#3978)
- Plan for moving oxy subcommands to oxyc, leaving the binary to start the server (#4020)
- Classic agent retirement — decision memo and plan (#4019)
- Org versus workspace grain — decision memo (#4033)
- Oxy-app-core gets a charter (S9) and a guard on its module list (#4023)
- Router assembly lifts after the contexts leave oxy-app, not as (b) part 2 (#4062)

### ⚡ Performance

- Orchestrator queue keys trees on root_task_id, indexes run_id, caps queue stats (#3967)
- A run's event stream is woken across pods by notify, and polls only as a safety net (#3994)
- The periodic driver claims workspaces per tick instead of scanning them all on every node (#3990)
- Custom-app agent-run stream wakes on the run-events NOTIFY instead of a 250ms poll (#4048)

### 🎨 Styling

- Credential-use enum carries its own doc, not the minting function's (#4029)

### 🧪 Testing

- Custom-app monitoring contract ferret depends on (#3972)
- Mark oxy-app's base out with a shrink-only boundary guard (#4066)

### ⚙️ Miscellaneous Tasks

- Skip the claude review on the release app's own release PR pushes (#3962)
- Reconcile builder knowledge cards with sdk/cli/skills (#4032)
- Reconcile builder knowledge cards with sdk/cli/skills (#4036)
- Classic-agent census script, and drop the stale examples schemas (#4045)
- Review gate says why a PR needs a high-risk approval (#4063)
- Release @oxy-hq/cli 0.12.0 (#4065)
- Pin airway 0.1.62 (sp_api Brand Analytics Search Terms) (#4064)
- Release 0.5.160 (#3999)

## [0.5.159] - 2026-11-05

### 🚀 Features

- Home app notification badges and a menu-bar top bar (#3877)
- Home widgets, a custom app's live card on the home with the button that does the next job (#3881)
- Experiments test one-date runs by permutation and read past data against a synthetic control (#3867)
- Staff feed of failed production function invocations across apps, for ferret's alert priority (#3886)
- Home layout with widget settings, groups and refresh hints, placed by an LLM or oxyc (#3885)
- Home widgets fold calm cards to a line and draw progress as a ring on regular cards (#3893)
- Custom-app function-failure page also opens a Minor All Quiet incident for ferret's triage (#3894)
- Home gives apps their own column and widgets a Today space, apps first on phones (#3896)
- A motion system for the app, and a home that never shifts or shouts when widgets arrive (#3898)
- One motion language for oxygen and custom apps, shipped in the sdk (sdk 2.24.0) (#3901)
- Home widgets for the right people, a simpler home per person, and today from the top bar (sdk 2.25.0) (#3902)
- Deprecate file duckdb; workspace data lives in airhouse (#3878)
- *(airway)* SFTP logins and keyed landing for the filesystem source (#3888)
- Experiment chart marks the pre window, switch and end dates; past data reads what a change left behind after it ended (#3887)
- Custom-app pager names a failed ctx call's cause, and admin can test an org's oltp connection (#3769)
- Mobile apps are com.oxygenhq.app on production, with oxygen dev beside them on the dev deployment (#3884)
- Home opens apps with a launch screen and marks what changed since the last visit (#3928)
- *(start)* Oxy start runs a local airhouse, and seeded workspaces get their tenants (#3929)
- *(examples)* The examples' local and training databases are the workspace's airhouse tenant (#3932)
- Custom-app branches, every plane of an app branchable per environment (#3940)
- Policy-engine phase 1 — a Rust host boots a TypeScript policy over deno_core ops (#3925)
- Agents check their own sandbox's page on their sandbox token (#3960)
- Home in two views, ask first and apps big, with a minimal top bar (#3961)

### 🐛 Bug Fixes

- Airhouse pool reuses an idle connection before opening a new one (#3882)
- Sdk shell tooltip draws on the host's --muted in both themes (sdk 2.23.1) (#3890)
- Custom-app early pushes, prefetched opens and their session, follow-ups to the dock PR (#3868)
- Function-failures feed accepts the last 7 days asked on a clock a moment behind the server's (#3892)
- Production error surfaced by weekly Sentry triage (#3907)
- *(duckdb)* A failed ducklake attach no longer returns or logs the catalog password (#3912)
- *(airhouse)* Deleting a workspace deletes its Airhouse tenant (#3911)
- Home scrolls as one page, apps fill the main column, Today and recent work share the side (#3919)
- *(airhouse)* Never remove a tenant another workspace still uses (#3923)
- *(agentic)* Stop the ask-agent and semantic heals that every pr posts (#3934)
- Workspace health leaves out deleted workspaces instead of listing them as unknown (#3939)
- Experiments guardrails, live control pin, flip retries and estimate reads (#3937)
- Oxyc env help suggests storage=empty, a mode the server accepts, not storage=own (#3943)
- Sandbox leftover airhouse copies expire from the fork; console offers their reset and keeps names on one line (#3944)
- Sandbox lifecycle follow-ups: copies clock, failed re-cuts, unwanted branches, and an honest environments panel (#3946)
- Sandbox lifecycle follow-ups: copies clock, failed re-cuts, unwanted branches, and an honest environments panel (#3946)
- Orchestrator keeps a delegating child's original_spec and retries timeout/cancel terminal writes (#3951)
- Shell shows connection only when offline, greets in the workspace's time zone, lists each recent question once (#3945)

### 💼 Other

- *(deps)* Bump github/codeql-action/upload-sarif from 4.38.2 to 4.39.1 (#3873)
- *(deps)* Bump taiki-e/install-action from 2.87.12 to 2.87.31 (#3872)
- Upgrade to preact 11 and @anthropic-ai/sdk 1.3 (sdk 2.26.0, create-oxy-app 0.10.0) (#3905)
- Bump prod-npm-minor-dependencies group (15 updates) with react-hook-form get() typing fix (#3957)
- *(deps)* Bump actions/upload-artifact from 6.0.0 to 7.0.2 (#3954)
- *(deps)* Bump actions/setup-java from 5.7.0 to 6.1.0 (#3953)

### 🚜 Refactor

- Retire the dead ExecutionContext tool-runtime + drop oxy-looker from core (#3915)
- Split the custom-app functions runtime and its tests into modules (#3920)
- *(airway)* Split build_filesystem; roadmap names airway 0.1.60 (#3917)

### 📚 Documentation

- Biweekly internal-docs distillation (#3904)
- Update product-context.md from recent changelogs (#3914)
- Refresh ownership matrix + CODEOWNERS (weekly) (#3913)
- Experiment examples for every way an experiment is read, on data with planted effects (#3926)

### ⚡ Performance

- *(preagg)* Evaluate a refresh_key with one query, not count+sample+profile (#3883)
- Orchestrator worker cap is per process and a wake names its task (#3918)

### 🧪 Testing

- Platform canary reads zero, one and 2,500 Airhouse rows through ctx.warehouse and /query (#3895)

### ⚙️ Miscellaneous Tasks

- Remove open-source self-serve leftovers (#3879)
- Move oxygen-internal jobs off github-hosted runners onto warpbuild (#3899)
- Fix resolve-matrix runner comment to match its warp label (#3900)
- Monthly dead code cleanup 2026-11-01, with its broken test and review nits fixed (#3908)
- Drop coverage and stop the public mirror re-running checks (#3921)
- Deploy metrics reads staging, release checks and production fixes from infrastructure (#3935)
- Internal-only Platform Pulse workflow commits the weekly delivery readings (#3933)
- Release 0.5.159 (#3909)

## [0.5.158] - 2026-10-29

### 🚀 Features

- Mobile apps on the oxygen design system (#3739)
- Release timeline and function call waterfall in the custom-app console (#3751)
- Oxyc works headless in claude cloud sessions, from mint to promote (#3787)
- Serve custom apps on customer-owned domains (#3786)
- Oxyc fn dev --read-through runs a handler's reads against a deployment, writes stay stubbed (#3795)
- Custom-app list rows carry their availability verdict, the console stops asking per app (#3798)
- Custom-app usage reads move to airhouse once a workspace is backfilled (#3799)
- Backfilled workspaces stop writing custom-app usage to postgres (#3802)
- Every PR names its roadmap line, checked by a roadmap merge status (#3805)
- The roadmap status asks the review whether behaviour changed before failing a trailer-less PR (#3810)
- World Model "Compared to peers" — an IDE cohort route and a section that names its comparison (#3140)
- Experiments — pre-registered experiments from design to report (#3662)
- Mobile ask with conversations, a live reasoning trace, what moved and an answer-ready push, and its server fixes (#3784)
- The apps-first program in one PR (W1, W2, W3, W6 and factory retirement 3a, 3c, 4) (#3848)
- Experiments per-wave effects and % lift outcome; a sparse unit keeps its gaps to itself (#3854)
- Apps open in the same tab, with a dock in every app (#3856)
- Experiments list sums up each reported run's result (#3860)
- *(secrets)* Refuse to start when the encryption key cannot open this database's sealed values (#3858)
- A hook drafts the roadmap trailer before a PR opens, and refuses one the status would fail (#3820)
- *(secrets)* Keep the master key in Postgres, sealed by KMS (#3861, into main) (#3865)

### 🐛 Bug Fixes

- Agentic-runtime every way a task ends reaches its run (#3716)
- Canary self-test reads invocation rows from api-custom-apps, where they moved (#3742)
- Agentic-runtime a failed oxy function is retried per its declared retries (#3782)
- Magic-link sign-in link names only this deployment's host (#3771)
- Workspace config writes in onboarding and database setup require a workspace admin (#3772)
- Github installations attach only for an org admin who owns the installation (#3773)
- The roadmap status asks what a PR is before asking for a trailer (#3809)
- Two main test failures — the warm pool's refill thread in the Sentry guard, and usage fixtures at microsecond precision (#3816)
- Airhouse connector reads a query once instead of paging it by OFFSET, which lost and duplicated rows (#3791)
- Admin panel layout on narrow windows (New app clipped, topbar wrapping) (#3851)
- Experiments report readability for unit outcomes and large retrospective runs (#3853)
- The staff Open Factory buttons show the Oxygen Factory mark, not a terminal icon (#3857)
- A connection *_var that names no secret is a named error, not localhost (#3859)
- Shell nav on phones is a labeled drawer, in HQ and in custom apps (sdk 2.23.0) (#3852)
- *(secrets)* Drop OXY_ENCRYPTION_KMS_KEY_ID; the row and the pod's namespace decide (#3869)
- An empty Airhouse result is an empty stream, not "connection closed" (#3871)
- A staging function call relayed to the factory keeps its staging environment (#3875)

### 💼 Other

- *(deps)* Bump MyAlbum/purge-cache from 2.2.0 to 3 (#3743)
- *(deps)* Bump anthropics/claude-code-action from 1.0.235 to 1.0.253 (#3744)
- *(deps)* Bump the prod-npm-minor-dependencies group across 2 directories with 26 updates (#3745)
- *(deps)* Bump @sentry/vite-plugin from 5.4.1 to 11.8.0 in the prod-npm-major-dependencies group across 1 directory (#3748)

### 🚜 Refactor

- Oxy core sheds the omni dependency (#3703)
- Retire dead core-agent wiring (intent classifier + metric collection) (#3737)
- Shed oxy-oltp + airhouse from core via a managed-connection resolver port (#3749)
- A function failure's kind is stored with it, not re-parsed from the text (#3797)
- Retire the last custom-apps re-export shims from oxy-app (#3800)
- Every custom-app usage read goes through one store choice (#3801)
- The console and oxyc read availability from the list row (#3803)
- Take the eval harness off ExecutionContext (old-executor Phase 5 step 1) (#3780)
- Remove Data Apps: viewing, running, the compile path, the config model, the preview and the health probe (#3835)
- Remove the Data App client methods from the sdk source and two stale agentic budgets (#3862)

### 📚 Documentation

- Platform roadmap opens every line with a plain-language headline anyone can read (#3747)
- Custom-apps roadmap plans wave 4 (#3794)
- Close the custom-apps refactor scope (#3804)
- Apps for customers, the factory for oxy engineers (#3811)
- Refresh ownership matrix + CODEOWNERS (weekly) (#3812)
- Data releases (w4) and per-app data freshness (w5) designs (#3818)
- Propose one home per org for the apps-first shell (design, two decisions open) (#3817)
- Update product-context.md from recent changelogs (#3813)
- Retire ExecutionContext (old-executor Phase 5) — the second-runtime convergence plan (#3750)

### ⚡ Performance

- Oxy functions start on pre-warmed fresh isolates, never reused (#3796)

### 🧪 Testing

- Approver notice tests run over the full schema, catalog test expects the access category (#3731)

### ⚙️ Miscellaneous Tasks

- Release @oxy-hq/cli 0.10.0, sdk 2.21.0, vite-plugin 0.4.0 and create-oxy-app 0.7.0 (#3788)
- Release @oxy-hq/cli 0.11.0 (#3808)
- Rust tests run only what a PR affects, sliced across up to four runners (#3831)
- Rust binary builds beside the test archive, partitions are sized by test count, demo_project selects its embedders (#3845)
- Release @oxy-hq/sdk 2.22.0 and @oxy-hq/create-oxy-app 0.8.0 (#3863)
- Stop release build cache misses and move to rust 1.99.1 (#3864)
- Reconcile builder knowledge cards with sdk/cli/skills (#3855)
- The oxy image's creation time is its commit's time, so dev deploys the newest commit (#3866)
- Release 0.5.158 (#3807)

## [0.5.157] - 2026-10-21

### 🚀 Features

- Slack notifications reach the right person — unlinked members found by email, platform notices dmed, sender named (#3614)
- Native push to ios and android (apns, fcm) with the notification id, plus a test notification endpoint (#3625)
- Mobile sign-in with pkce and an oxygen:// redirect, plus GET /api/me/apps for the native apps (#3624)
- Notification categories for mobile, a notifications page, and mutes by app, category and kind (#3626)
- Platform facts carry each app's customer use and the org's priced llm cost (#3637)
- Deep notification settings: pause, quiet hours, per-node channels and floors, device controls (#3640)
- Custom-app log tail — a live sse tail of an environment's function output and oxyc logs --follow (#3638)
- Sdk manifest schema as the one oxy-app.json contract; one-step first publish (#3645)
- Mobile ios and android apps for milestone a, token sign-in, apps, app webview and notifications (#3628)
- Mobile ios browser sign-in, an apps-first home with ask, and push registration (#3633)
- Custom-app promote and rollback, plus schedules, webhooks and run now outside production (#3639)
- Ios simulator push from a debug server, and mobile sign-in goes straight to the chosen provider (#3631)
- Web push prompt in the inbox, and pushes that name their app and kind (encrypted, ids and config only) (#3642)
- Oxyc fn dev runs a function locally on the testing context (#3676)
- Custom app console sends a test notification as the app, to the caller alone (#3706)
- Admin custom-app secrets per environment, promote warnings and sandbox list (#3619)
- Mobile milestone b app work: android browser sign-in, home, svg icons, ask, notification settings, ios fixes (#3672)
- Custom-app open tabs detect new builds and recover stale chunks (#3620)
- Oxyc device-code approval for agents no browser can reach (#3724)
- The device-code approver is told through notifications; GitHub-signed custom-app webhooks; sandbox mints by org/app (#3723)
- A device-code request names its approver, who is told through notifications (#3728)

### 🐛 Bug Fixes

- Predict impact form is optional, absent for a recomputed non-linear composite (#3555)
- Semantic query results carry iso timestamps, not rust debug strings (#3634)
- Orchestrator heartbeat survives one failed write and stop always fires its tokens (#3573)
- Agentic-runtime fences every owned queue write on claim_epoch (#3661)
- Custom-app log tail requires app admin for every environment (#3664)
- Examples analytics agent asks for claude-sonnet-4-6, a model its config declares, so it runs (#3671)
- Mobile ios icons load without flashing monograms, and what-moved asks a question ask can answer (#3670)
- Batch custom-app handlers write the same audit rows as the single ones (#3691)
- Run-failed notices alert once per failing streak with a daily reminder, not on every failed run (#3680)
- Partner console takes AuditedBy from the admin apps handlers (#3695)
- Airhouse usage test compares timestamps at postgres precision (#3697)
- Agentic-runtime drops a child result its parent no longer waits for (#3689)
- Task-kind and route-catalog scanners follow the registry into oxy-server (#3714)
- A missing op context refuses the host call instead of panicking (#3711)
- Agentic-runtime boot cleanup leaves runs a live peer is driving (#3704)
- Oxy-app compiles again after the api-custom-apps serving lift (#3715)
- Custom apps sandbox refusal test covers the console's test notification route (#3710)
- Simulation probe reads induced composite inputs by their source alias (#3617)
- Remount every custom-app route, provide the required background jobs, wire the function runtime and seed hooks after the api-custom-apps lift (#3719)
- Predict baseline reads every input a reached composite reads, induced ones by their source alias (#3651)
- Test scanners and the sandbox fixture follow the custom-apps vertical into its crate (#3721)
- Oxy-api-custom-apps database tests join the serial-db group (#3726)
- Oxyc standalone binaries compile tsdown's bundle, so the sdk testing subpath resolves (#3727)
- Api-custom-apps skills symlink resolves, and two guard messages name the moved crate (#3725)
- Admin user directory and status honour a bounded staff grant (#3622)
- Postgres connector reports the server's refusal, not the last unreachable address (#3729)

### 💼 Other

- Oxyc ci template and init-ci generate pnpm 11 setups (#3621)
- *(deps)* Bump coverallsapp/github-action from 2.3.7 to 2.3.8 (#3611)

### 🚜 Refactor

- Oxy functions engine seam and deno_core 0.412 bump (#3627)
- Report the image tag, not the semver, in the api, the version badge and deploy messages (#3623)
- Telemetry service.version names the image tag, shared with /api/version (#3630)
- Web-app one app lifecycle card and shared lifecycle query (#3644)
- One host-op registry; broker enforces capability and env policy (#3647)
- Seed the oxy-custom-apps domain crate with the seam-free modules (#3677)
- Typed build state and lock-resolved targets for the custom-app production move (#3678)
- Retire the apps build-id columns, environments are the only pointer store (#3685)
- One mount and one guard stack for the admin app routes; one app verdict at the api edge (#3674)
- Typed host errors for oxy functions, text unchanged (#3684)
- Oxyc calls the customer-apps routes, not the admin alias (#3682)
- Stop mirroring the retired apps build-id columns (#3686)
- Compiled_reader and preagg_context move down to oxy-app-core (#3683)
- Drop the retired apps build-id columns (#3690)
- Delete the /api/admin/apps alias, /api/customer-apps is the only mount (#3694)
- Custom-app auth, cache and environment-resolution modules move down to oxy-custom-apps (#3696)
- Functions seam traits, audience types and the job trigger move below oxy-app (#3701)
- Keep the access-verdict cache accessors private to oxy-custom-apps (#3700)
- Custom-app staging pin logic moves down to oxy-custom-apps (#3702)
- Oxy-server hands the custom-app task kinds, background work and outer mount in through SurfaceSeams (#3712)
- The remaining custom-app leaves and the notification service move down to oxy-app-core (#3709)
- The custom-app gate's decision half moves down to oxy-custom-apps (#3708)
- Oxy-api-custom-apps serves the custom-app bundle, storage, health, logs and activity routes (#3713)
- Oxy-api-custom-apps owns functions, publish, sandboxes, secrets, migrations and the admin console; v8 leaves oxy-app (#3717)

### 📚 Documentation

- World model calibration layer and a comparison with palantir's ontology (#3570)
- Mobile host app proposal, native ios and android apps to open custom apps and receive their notifications (#3613)
- Add ClickBench performance results to the Airhouse page (#3648)
- Palantir replenishment app shown in red as the manual engineering step (#3649)
- Custom-apps architecture assessment and refactor roadmap (#3643)
- Palantir comparison frames the ontologies as transaction-first vs. analytics-first (#3650)
- Gateway, the software factory, joins pylon and matrix as the top layer of oxygen nexus (#3655)
- Gateway says the sdk runs agents and automations configured in the project but does not create them (#3658)
- Custom-apps roadmap status after the wave-1 merges (#3660)
- Company-facing platform roadmap (#3663)
- Custom-apps roadmap marks #3659 merged and the open prs as reviewed (#3666)
- Custom-apps roadmap gets a deferred list and corrected per-request numbers (#3692)
- Refresh ownership matrix + CODEOWNERS (weekly) (#3667)
- Custom-apps roadmap records the second lift and closes wave 3 with measured numbers (#3720)

### ⚡ Performance

- Cache function artifacts and resolved env, one invocation pipeline (#3659)
- Bounded custom-app caches, one cached resolver, cached data-plane gate (#3646)
- Custom-app usage writes leave the request path; compressed html is memoised (#3679)
- Custom-app usage batches also land in the workspace airhouse (#3688)
- A function invocation reaches v8 in 12 queries, not 14 (#3698)
- Oxy functions run on pooled isolates started from a snapshot (#3699)
- A function invocation reaches v8 in 11 queries (6 for a member); no-role memo and one workspace read (#3707)

### ⚙️ Miscellaneous Tasks

- Release @oxy-hq/cli 0.9.0, @oxy-hq/vite-plugin 0.3.0 and @oxy-hq/create-oxy-app 0.6.0 (#3629)
- Open-source mirror leaves out mobile/, the native apps stay internal (#3635)
- Test job adds swap before its test-compile memory peak, and logs a memory watermark (#3632)
- Give the test job's postgres services 1g of shared memory (#3665)
- Release 0.5.157 (#3657)

## [0.5.156] - 2026-10-15

### 🚀 Features

- Sign-in is one plain card — every way in on screen at once, fewer words, a stable handle on each control (#3532)
- Admin staff & partner tokens, every personal token that carries a standing, with revoke (#3534)
- An oxyc login lasts a year instead of 90 days (#3537)
- Agent token, a short-lived credential an agent asks for itself and its engineer approves once (#3543)
- A sandbox agent token can be granted an app's staging, with guards on what its draft publish touches (#3545)
- *(reconcile)* A group_by check names its disputed segments (#3560)
- Custom apps notify people with ctx.notify — inbox, push, email and slack, content kept in the org's store (#3579)
- Ctx.platform.facts for apps in internal orgs (#3588)
- Notifications reach phones, custom apps and the platform's own events (#3589)
- One installable bundle of Oxy platform skills, with a reminder in the custom-apps console (#3584)
- Sandbox follow-ups — checks run --browser, builds record where they were published, bounded template renders (#3603)

### 🐛 Bug Fixes

- The staff & partner tokens page tells a token session to sign in, and the list never shows a token twice (#3536)
- Sessions are signed with a per-deployment key, not a source constant; one account per email, whatever its case (#3539)
- Cli login page asks before it hands the session token to a program on this computer (#3538)
- An oxyc login lasts no longer than the tightest lifetime cap among its owner's orgs (#3540)
- Email lookup lowers both sides in Postgres and has an index; each instance logs a session-key fingerprint (#3541)
- Airway runs whose load completed no longer read failed after a server restart (#3379)
- Web-app hq lands on the workspace with apps and shows the org's apps from other workspaces (#3582)
- Web-app hq lands on the workspace with apps and shows the org's apps from other workspaces (#3582)
- Metric tree predict and opportunity pass the workspace's warehouse dialect (#3558)
- Skills-reconcile runs after each Skills publish instead of on push (#3594)
- Web-app vitest — pin react-hook-form to 7.89.0, 7.90.0 crashes clearing an optional form section (#3610)

### 💼 Other

- Bump @oxy-hq/cli to 0.8.0 (#3531)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 12 updates (#3549)
- *(deps)* Bump the prod-npm-minor-dependencies group across 2 directories with 9 updates (#3548)
- *(deps)* Bump actions/upload-artifact from 4 to 6 (#3547)
- *(deps)* Bump dorny/paths-filter from 4.0.2 to 4.0.3 (#3546)
- *(deps)* Bump astral-sh/setup-uv from 10.2.0 to 10.3.0 (#3591)
- *(deps)* Bump dtolnay/rust-toolchain from 1.98.1 to 1.120.0 (#3590)
- *(deps)* Bump docker/build-push-action from 7.3.0 to 7.4.0 (#3606)
- *(deps)* Bump jlumbroso/free-disk-space from 1.3.1 to 2.0.0 (#3605)
- *(deps)* Bump the prod-npm-minor-dependencies group across 1 directory with 32 updates (#3609)
- *(deps)* Bump docker/setup-buildx-action from 4.3.0 to 4.4.1 (#3612)

### 📚 Documentation

- Update product-context.md from recent changelogs (#3568)
- Refresh ownership matrix + CODEOWNERS (weekly) (#3566)
- Customer insight proposal, an accounts app on our own platform instead of a crm in the admin panel (#3576)

### 🧪 Testing

- The agent token's bad-mint test names the token, so the hours are what it is refused for (#3544)
- Pin that compile discovery skips .claude/worktrees agent copies (#3556)

### ⚙️ Miscellaneous Tasks

- Release @oxy-hq/cli 0.8.0 (#3533)
- Automated review pipeline with focused lenses, a verifier, review-gate and weekly metrics (#3577)
- Reconcile builder knowledge cards with sdk/cli/skills (#3595)
- Rust jobs install 1.98.1 again — dependabot moved the toolchain pin to a rust that does not exist (#3604)
- Release 0.5.156 (#3564)

## [0.5.155] - 2026-10-07

### 🚀 Features

- Custom-app sandboxes — an environment per engineer or agent, driven end to end from the cli (#3431)
- Oxyc apps — what is registered, live, healthy and used, across organizations (#3433)
- Custom-app sandboxes get their own app-database schema on the org's oltp staging branch (#3448)
- Airway start, backfill, cancel and reset routes are served by any replica, not only the factory (#3451)
- Custom-app function calls run on any replica (#3447)
- Fleet ide can leave every queued job but compiles to the workers — OXY_IDE_DEFER_QUEUE_WORK, off by default (#3452)
- Custom-app procedure runs execute on the task queue, at most once — a deploy no longer kills a run in flight (#3446)
- Custom-app staging from the console — asks held, automation runs refused, the preview cookie retired (#3458)
- Custom-app issues — failures grouped the way the pager groups them, in the admin dossier (#3493)
- Compile boundary carries markdown context documents, so a chat on a pod with no working copy reads them (#3497)
- Compile status says when a revision cannot be compared, and a gated periodic check recompiles a stale workspace (#3495)
- Compile request is one call that compiles a pushed branch from the commit github has, as staging (#3501)
- Admin and traces consoles — failures, logs and traces read as ruled lists with aligned figures and labelled ids (#3506)
- Insights delivery — a monitor scan posts the anomalies it newly found to the org's Slack, once each (#3504)
- Monitor preview — a dry run of one monitor says what the next scan would flag, and writes nothing (#3509)
- Workspace health history — each status change is kept, and the health tab says how long each one lasted (#3510)
- Previews and app staging compile a pushed branch on any pod, and send an unpushed one to the factory (#3507)
- Api tokens — personal tokens across workspaces, org service accounts, github oidc trusted access, key audit (phases 1–5) (#3408)
- Sandbox agent token — an agent's own credential for the custom-app sandbox loop, approved once in a browser (#3511)
- Admin sandbox agent tokens page, and the audit log names the token and client behind a row (#3516)
- Custom apps weekly usage report — emailed to global admins, shown in admin, with a per-admin email switch (#3514)
- Oxyc login-link signs a browser in as a personal token, so an agent has a session on a deployment (#3528)

### 🐛 Bug Fixes

- Release showcase starts on a repository_dispatch, re-captures merged prs, and goes red when slack refuses uploads (#3409)
- Magic-link sign-in no longer refuses gmail and other blocked mailbox domains (#3424)
- Metric-tree-scenario waits for the predicted impact before the judge reads the canvas (#3421)
- Clickhouse log and trace queries bind or escape caller input — a backslash could break out of the literal (#3425)
- Agentic ide-save presses the platform's save shortcut — meta+s is not bound on linux ci (#3426)
- Ide reads and saves on a detached head, and branch-only actions say why they cannot run (#3428)
- Sql literals are escaped as each engine reads them — a backslash could end one early on clickhouse and others (#3429)
- Typescript lint backlog and the web-app bugs found fixing it (#3434)
- Web-app unit suite and test typecheck are green and now gate, plus the remaining known bugs (#3443)
- Custom-app functions can upload to a url their own invocation minted outside production (#3445)
- Migration lock polls instead of blocking (#3444)
- Sqlquote escapes by the engine its sql is sent to — a backslash could end the literal on clickhouse and others (#3437)
- The rest of the noticed bugs — data, saves, accessibility, dead code and secrets (#3456)
- Admin staff scope — a grant bounded to named orgs is narrowed on every org-owned admin surface (#3442)
- Data app viewer values are data not templates; bigquery schema param and sdk useQuery params quoted per engine (#3449)
- Custom-app ask records its caller for recovery, and cancel no longer fails a finished or leased run (#3475)
- Release build — oxy-api-source-upload raises the recursion limit the optimized build has overflowed since #3460 (#3476)
- Stale-run cleanup spares a claimed entry — a serve boot no longer fails a run a driver is still preparing (#3474)
- Web-app coordinator, observability and camera fleet stop sending the ide's ?branch=, which pinned them to one pod (#3485)
- Observability consoles — a linkable traces view, a summary strip that renders, app logs by request (#3488)
- Agent traces, metrics and execution analytics are confined to the workspace that ran them (#3491)
- Agentic recovery resumes a parent whose children have all reported once, with their answer (#3499)
- The world-model graph reads the compiled revision and is served by any replica (#3492)
- A world-model display config that could not be read is a retryable 503, not an unfiltered graph (#3498)
- Coordinator run history, recovery and queue health are served by any replica (#3489)
- Production error surfaced by weekly Sentry triage (#3470)
- A function's request body is on its heap once, not twice — and an exceeded_memory page says how to read it (#3503)
- Custom-app zone falls back to customer-apps under the org-subdomain zone, so dev and staging get staging hosts (#3500)
- The invoke script takes the request body before it calls __buildCtx (#3508)
- Token lifecycle audit rows carry only their own org's grants and apps (#3518)
- Prepare-release tags only oxy release commits, not oxyc's chore: release @oxy-hq/cli (#3525)
- The approval page stops splitting an email mid-word, and oxyc names the sandbox it publishes to (#3527)
- Restore @playwright/mcp, which .mcp.json launches and the monthly dead-code cleanup removed (#3529)

### 💼 Other

- Queue heavy cargo recipes on a machine-wide build lease (#3387)
- Workspace clippy policy — bug-shaped lints are errors, cosmetic groups are off (#3427)
- Typescript lint policy — type-aware bug rules are errors, cosmetic rules are off (#3430)
- Bump airlayer to abe99c2 — unresolvable rollups refuse instead of dropping (#3392)
- Every surface crate pins recursion_limit 256, and a guard fails the build when a new one does not (#3479)

### 🚜 Refactor

- Extract frontline into a sibling crate (oxy-api-frontline) (#3390)
- Extract source uploads into a sibling crate (oxy-api-source-upload) (#3397)
- Oxy-platform drops agentic-runtime — the task-router listener is typed platform-side, mapped in oxy-app (#3436)
- Oxy-shared owns SemanticLayerError so the bottom crate depends on no domain crate (#3435)
- Route catalog moves above oxy-app — a surface-crate edit stops recompiling oxy-app (#3438)
- Oxy_app::surface — the one contract surface crates import oxy-app through, enforced by a test (#3439)
- Oxy-tenancy domain crate — org teams and app-access grants move below oxy-app (#3441)
- Admin seam on SurfaceSeams — extracted surfaces mount staff-console sections behind a capability guard (#3454)
- Tenancy moves into oxy-api-tenancy — organizations, org teams, org logo and the staff org/workspace sections (#3460)
- A sandbox agent token's refusals answer in one json shape, whatever the route (#3519)

### 📚 Documentation

- Figure 1 and restructure for the Data Infrastructure pages (#3405)
- Tighten World Model and Data Infrastructure intro pages (#3417)
- Add a Custom Apps overview with its Figure 1 (#3419)
- Biweekly internal-docs distillation (#3420)
- Previews overview page, index rows for the previews docs, and two ide git findings (#3418)
- Crate boundaries — surface-crate rules S1–S7 and a review of every workspace crate (#3432)
- Design for a scoped credential an agent holds to drive the sandbox loop (#3450)
- Domain-boundaries records the tenancy extraction as shipped and L4 as what the backlog still lists (#3466)
- Update product-context.md from recent changelogs (#3473)
- Refresh ownership matrix + CODEOWNERS (weekly) (#3472)
- The plan to retire the factory — compile from git, chat off the filesystem, no ide; the fleet guide records what shipped (#3480)
- Remove orphaned agents context partial with a dead link (#3482)
- Add Air Conductor page for the durable task engine (#3481)
- Airconductor is one word, and new docs/build pages stage on a plain git add (#3487)

### 🧪 Testing

- The organizations mount is pinned where oxy-server composes it, not in oxy-app (#3468)
- Fleet route checks that could not fail — org and github mounts, the serial-db group, fleet-routes.tsv (#3477)
- Web-app unit tests drop persist-and-sync, whose 100 ms restore timer outlived jsdom and failed an all-green run (#3502)
- The token settings flows describe the redesigned list, which no longer shows the token prefix in the row (#3515)

### ⚙️ Miscellaneous Tasks

- Local airhouse stack tracks image 0.1.51, and its minio image exists again (#3416)
- Prod gate's sentry query looks back 14 days, and mirror pushes queue instead of racing (#3440)
- Local stacks pull minio from ghcr.io/oxy-hq, a copy we own, instead of chainguard's registry (#3453)
- Release @oxy-hq/cli 0.6.0 (#3457)
- Custom-app checks run off the quarter-hour so dropped schedule ticks stop silencing the prod monitor
- A build that stays broken is said each working morning, with how long — and its runs are read unfiltered (#3478)
- Release showcase takes its pictures at release, not on every pr push (#3483)
- Release showcase checks the bot is in the channel before it spends (#3512)
- Claude review cannot pass unfinished; one reviewer, one pass, no subagents, told its $5 budget (#3517)
- Release @oxy-hq/cli 0.7.0 (#3513)
- Monthly dead code cleanup 2026-10-07 (#3524)
- Weekly release PR opens Monday 10:00 UTC+7 instead of Thursday (#3530)
- Release 0.5.155 (#3526)

## [0.5.154] - 2026-10-01

### 🚀 Features

- Re-land the compile backoff index for 0.5.154 (#3337)
- Deploy train slack messages say what happened, what it means for customers, and who acts (#3368)
- A kiosk admin can leave kiosk mode from the tablet, and enrolling a signed-in browser warns first (#3375)
- Stage a semantic-model change behind a custom-app draft, and ctx.semantic reads the compiled revision (#3370)
- Release showcase — screenshots and videos of each feature under the prod release announcement (#3391)
- Airway bumps open themselves — a new airway release becomes a pr in oxygen-internal (#3407)
- Previews — test workspace, pipeline and app changes on real data before they ship (#3381)
- Admin console staging link, and agentic browser tests pass again in ci (#3412)

### 🐛 Bug Fixes

- Blank workspaces recompile, and oxyc-created invitations link to the real host (#3342)
- Promote's prod pr body died on printf reading '- ' as an option (#3344)
- Telemetry links an unsampled inbound traceparent instead of adopting it, so a caller can't drop oxy's span (#3347)
- Oxy worker wires observability at boot — its span channel was never drained and its app events were dropped (#3355)
- Custom apps — stop a release that would break a working function, and make its failures visible (#3353)
- A retried preflight block tells slack once, and a misspelt mode says it runs as warn (#3357)
- The preflight's first run on a deployment records a baseline instead of blocking (#3358)
- Platform pool probe labels a dead postgres server_unavailable instead of timeout, which read as a full pool (#3359)
- Release checks mint the bump-PR token from the org app — 27 staging passes never reached the prod PR (#3365)
- Clickhouse SimpleAggregateFunction(f, T) decodes as T, so a quoted UInt64 inside one is a number, not a string (#3367)
- The analytics agent served rollups built from since-edited definitions (#3278)
- A database 500 tells you which side of the wire broke (#3277)
- Production error surfaced by weekly Sentry triage (#3364)
- A promote that re-hashes a rollup builds it now, not a heartbeat later (#3279)
- Trusted publishing records a machine publish with no user instead of the nil uuid (#3376)
- Web-app sentry on every build — under the deploy train the stable-only dsn left production's bundle dark (#3383)
- Deploy train says a stuck release once per reason per working day, and links the sentry errors that block it (#3382)
- Preagg cycle builds from the promoted revision, not the worker's absent working copy (#3349)
- The routing guard reads api sources by path, so two app.rs files no longer hide the /apps handlers (#3385)
- Deploy train promotes a commit whose internal CI is red, and the prod PR opens with a warning instead (#3386)
- Admin console no longer toasts "You don't have permission" at App Operators on every page (#3394)
- Add workspace-hack to oxy-world-model, unbreaking main's hakari check (#3389)
- The staging deploy marker names oxy-web too — the web project had no deploy in any environment (#3413)

### 💼 Other

- *(deps)* Bump github/codeql-action/upload-sarif from 4.37.9 to 4.38.1 (#3321)
- *(deps)* Bump the prod-npm-minor-dependencies group across 1 directory with 2 updates (#3323)
- Pin airway to the filesystem row-batching fix (airway-internal#211) until 0.1.49 is tagged (#3360)
- *(deps)* Bump astral-sh/setup-uv from 10.0.1 to 10.2.0 (#3322)
- Pin airway to the 0.1.49 tag instead of a main rev (#3366)
- Workspace-hack, worktree slots, target gc and a pinned toolchain for faster Rust iteration (#3356)
- *(deps)* Bump anthropics/claude-code-action from 1.0.183 to 1.0.235 (#3399)
- *(deps)* Bump the prod-npm-minor-dependencies group across 2 directories with 9 updates (#3401)
- *(deps)* Bump github/codeql-action/upload-sarif from 4.38.1 to 4.38.2 (#3400)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 10 updates (#3402)
- *(deps)* Bump the prod-npm-major-dependencies group across 1 directory with 2 updates (#3404)
- *(deps)* Bump the prod-npm-major-dependencies group across 2 directories with 2 updates (#3403)

### 🚜 Refactor

- The custom-app preflight only reports, in one file (#3362)
- Per-org oltp is always on — remove the oltp feature flag and kill-switch (#3369)
- Introduce oxy-world-model crate; move world_model_config into it
- World-model crate ownership, short-form re-export, drop dead config load
- Extract documents into a sibling crate (oxy-api-documents) (#3388)

### 📚 Documentation

- The ide is scraped now — platform-metrics records how, and what an empty vm/oxy-ide means (#3336)
- The carrier hold covers the re-land too, because the train promotes images (#3338)
- Custom-app availability guidelines — the team standard for keeping apps up (#3341)
- Platform-metrics opens with how to use it — dashboards, jobs, reading a quiet panel (#3340)
- The trace health dashboard is in both clusters — link it, and say it is applied by hand (#3343)
- Platform canary first ran on 2026-09-25 with reduced steps — record them, and never unset prod's list (#3346)
- Prod needs a named carrier before the index re-land, and a dispatched proposal lasts one pass (#3345)
- Postgres-outage readiness decision memo, and the isolate-limit readout says retune no earlier than 2026-10-09 (#3348)
- Deploy pipeline is live — quick reference, how a change is tested, and where a release comes from (#3351)
- Airway replacing buffer is <schema>_raw.<table>, and the fold runs on every load (#3352)
- Victoriametrics' increase() catches a counter born at 1 — platform-metrics stated prometheus' behaviour as ours (#3354)
- Platform canary runs its clickhouse steps on staging, and a prod runbook restores the full list (#3361)
- Refresh ownership matrix + CODEOWNERS (weekly) (#3372)
- Release and deploy docs catch up with the train — who sees what, versions vs builds, hotfix to prod, rollback floor (#3377)
- Platform canary — staging runs its full step list; shape_zoo caught the SimpleAggregateFunction quoting bug (#3384)
- Update product-context.md from recent changelogs (#3373)
- World model controls and evaluation, data infrastructure restructure (#3320)
- World model diagram broken on the published site (#3396)
- Nexus figure 1, remove data apps and lovable, broaden automations (#3398)

### 🧪 Testing

- Agentic browser tests run in enterprise mode by default (#3395)

### ⚙️ Miscellaneous Tasks

- Retire the 0.5.153 carrier scaffolding (#3339)
- Drop the two tables the blocking custom-app preflight kept (#3371)
- Monthly dead code cleanup 2026-10-01 (#3414)
- Release 0.5.154 (#3415)

## [0.5.153] - 2026-09-25

### 🚀 Features

- A typed test context so a function's unit tests meet the host's real gates (#3316)
- Ci can run an app's checks with a trusted role, and store no key (#3325)
- Sign and digest-pin the oxy image, weekly dora metrics, kargo decision (#3326)
- Tolerate migration ledger rows from a newer release (revert-safe migrations) (#2786)
- Make 0.5.153 the carrier release for ledger tolerance (#3334)
- Label every custom app and function by default — no watchlist env var to maintain (#3333)

### 🐛 Bug Fixes

- A compile that dies before it starts must still trigger the backoff (#3329)
- Promote reads infra with the infra token, and sentry with the repository token (#3332)
- Web-app acting-as banner no longer pushes the rail's user menu off screen (#3331)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 12 updates (#3324)

### 📚 Documentation

- Bring docs/ in line with the code on main (#3330)

### ⚙️ Miscellaneous Tasks

- The release checks need three secrets, not seven, and the schedule turns itself on (#3319)
- Release 0.5.153 (#3328)

## [0.5.152] - 2026-09-24

### 🚀 Features

- Custom-app environments phase 1a returns, and the last pager and sdk gaps close (#3308)
- Give the canary an anonymous entry point an external probe can call (#3315)
- Airway cursor reset — rewind a pipeline without dropping what it landed (#3268)

### 🐛 Bug Fixes

- Ship the admission ceilings loose — a tight guess manufactures the incident (#3314)
- The probe needs no signature, so it needs no secret anywhere outside the app (#3318)

### 📚 Documentation

- Record what the 0.5.151 cut actually did — and that ancestry was the wrong test (#3312)
- The 0.5.152 checklist, for the release that is forward-only (#3310)
- The custom-app shell already survives a Postgres outage — readiness does not (#3317)

### 🧪 Testing

- The route label's cardinality argument had no test that could fail (#3306)

### ⚙️ Miscellaneous Tasks

- Release 0.5.152 (#3309)

## [0.5.151] - 2026-09-23

### 🚀 Features

- Oxyc refuses to publish a function that calls a capability its manifest lacks or a global the isolate does not have (#3282)
- Platform metrics — the third signal, one instrument set behind two readers (#3286)
- Bound what one custom app can take from the shared serve process (#3287)
- Bound the custom-app bundle cache in bytes, not entries (#3289)
- Custom-app environments — the shadow model (phase 1a, supersedes #3166) (#3299)

### 🐛 Bug Fixes

- Stopping oxy serve no longer removes database containers it did not start (#3253)
- Work spawned inside the agentic and connector crates keeps the sentry hub (#3252)
- Warehouse conversions keep wide integers exact, read "char" columns, and floor pre-1970 nanoseconds (#3251)
- A caught host-call failure's fingerprint carries its message digest, so a new break on a routine op still pages (#3249)
- Sdk an abort the hook did not cause left it loading forever (#3274)
- The sentry data-plane scan covers every gate entry point, and the metric-tree warehouse read carries the hub (#3291)
- A host-call success clears a caught failure only for the same target, and the caller-error markers are anchored to the host's own messages (#3292)
- The boot limit resolution never ran — tracing skips field exprs when disabled (#3295)
- An airway task that can never run must fail, not defer in silence (#3261)
- The corrected isolate claim survived in the one place that ships it (#3301)
- An app's own argument errors never page, and two vendors' timeouts are two patterns (#3297)
- The functions sdk context type matches the host for ctx.query and ctx.crypto (#3298)
- Seed the sync counters an alert can actually be written against (#3302)

### 💼 Other

- *(deps)* Bump the prod-npm-minor-dependencies group across 1 directory with 17 updates (#3288)

### 🚜 Refactor

- Retire the oxy LLM provider crates (LLM consolidation, part 2/2) (#3254)

### 📚 Documentation

- Rebrand landing page to Oxygen Nexus (#3293)
- Update product-context.md from recent changelogs (#3265)
- Deploy day for a pager change, and the 0.5.151 rollout checklist (#3290)
- Correct the abandoned-isolate claim — the worker does create isolates (#3300)
- Spec for a typed test context in the functions sdk (#3296)
- *(custom-apps)* Environments design (staging, dev slots, promote) and Phase 1a plan (#3162)
- The release checklist matches what main actually carries, and names the cut decision (#3303)
- Refresh ownership matrix + CODEOWNERS (weekly) (#3264)
- The starvation counter counts episodes, and its comment said probes (#3304)

### 🧪 Testing

- The platform canary declares which host ops each step exercises, and a test fails when one has no step (#3283)
- Pin the production cache wiring, and say what keeps the limit gauge honest (#3294)

### ⚙️ Miscellaneous Tasks

- Canary coverage follow-ups — refusal-step rollout note, backend-agnostic storage list, one source-scan helper (#3284)
- Every platform pull request publishes and runs the platform canary (checkpoint 1) (#3281)
- Release 0.5.151 (#3280)

### ◀️ Revert

- Custom-app environments phase 1a rides 0.5.152, not the pager-burst release (#3305)

## [0.5.150] - 2026-09-22

### 🚀 Features

- Weekly Sentry production triage — an issue every Monday, a draft PR when the fix is clear (#3250)
- Update language server list and add API configuration options in project.yml
- The kiosk is the store's — its own roster, an A-Z rail, a 30-minute idle default, and an update route (#3248)
- Admin console kit — one page frame, one async state, one status vocabulary (#3256)
- Custom apps admin is a fleet and a console, not four tabs over a three-row table (#3263)
- The app console leads with the preview, and only one control claims ⌘K (#3272)
- Store tablet sign-in — the kiosk opens the crew app, and the name picker fits a whole crew (#3267)

### 🐛 Bug Fixes

- The two production defects the weekly Sentry triage found (#3255)
- Status text misses AA on the tint it is designed to sit on (#3260)
- The org drain retried a failed page forever, and /admin/tenants was never stranded (#3269)
- A failed org drain told the org pickers there were no organizations (#3273)

### 📚 Documentation

- Custom-app guard — design, runbook and observability (#3238)
- The custom-app checks schedule is the last setup step, not the first (#3259)

### ⚙️ Miscellaneous Tasks

- Custom-app guard follow-ups — worktree fmt, the canary's optional check-in secret, merged infra notes, zoo timing (#3247)
- Update Rust version to 1.98.1 in Dockerfiles and related scripts
- Release 0.5.150 (#3246)

## [0.5.149] - 2026-09-18

### 🚀 Features

- Custom-apps admin — one status column and real filters; v0 and local sources removed (#3244)

### 🐛 Bug Fixes

- Agentic run routes acted on runs from any workspace, given the id (#3201)
- Key Airway's cursor and audit state by workspace, not name alone (#3206)
- Agentic-airway run history leaked across workspaces with the same pipeline path (#3193)

### 🚜 Refactor

- Consolidate LLM stack onto agentic-llm (part 1: config relocation + eval judge) (#3190)

### 📚 Documentation

- What the prod check found for the shared Airway cursor (#3205)

### ⚙️ Miscellaneous Tasks

- Release 0.5.149 (#3245)

## [0.5.148] - 2026-09-17

### 🚀 Features

- Custom-app checks — the manifest flag, oxyc checks run, and the platform canary (#3236)
- Kiosk login shows only crew sign-in, with account sign-in behind an admin modal (#3243)
- Crew kiosk enroll link as a QR code, and a new link when it's lost (#3242)

### 🐛 Bug Fixes

- Settings can set the external_id an app keys a location by (#3225)
- Sentry logs from the data plane keep their shape only, and every gated spawn carries the hub (#3239)
- Web-app sentry records only errors, and the release build uploads sourcemaps (#3234)
- *(cameras)* Bound each airhouse connect attempt, so a rollout can't wedge ingest for an hour (#3240)
- Custom-app functions page on a caught host-call failure (#3223)

### 🧪 Testing

- Custom-app functions and the shape zoo run end to end through a published app (#3233)

### ⚙️ Miscellaneous Tasks

- Release checks gate the prod bump on staging, with the sentry signal (#3237)
- Release 0.5.148 (#3241)

## [0.5.147] - 2026-09-17

### 🚀 Features

- The document model — folders, documents, versions, visibility and search (#3087)
- *(airway)* Scope a chunked backfill to resources, and keep that scope on resume (#3184)
- Custom apps store data by its shape — ctx.airhouse, ctx.oltp.tx, read-only customer warehouses, placement guard (#3187)
- Airway sql_database can hold its DSN as a managed secret (#3141)
- Custom-app fleet health, low-traffic detection, and function meters (#3207)

### 🐛 Bug Fixes

- Make the workspace_path presence check a build failure, not a habit (#3153)
- Sentry signal — real levels, one issue per log line, airhouse errors keep their cause (#3204)
- Custom-app fleet health collides with the external liveness route (#3227)
- Sentry records errors only and drops custom-app log targets (#3221)
- Custom-app requests, runs and jobs carry a sentry surface tag that before_send drops (#3222)

### 💼 Other

- *(deps)* Bump docker/login-action from 4.4.0 to 4.6.0 (#3228)
- *(deps)* Bump taiki-e/install-action from 2.85.7 to 2.87.12 (#3229)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 10 updates (#3230)

### 🚜 Refactor

- Retire the runs table and pre-agentic run store (#3160)
- Remove deprecated permissions and settings from .claude/settings.json

### 📚 Documentation

- Ground LLM provider strategy Phase 2 (reachability + measured build-null) (#3189)
- Design for per-workspace Airway cursor and audit state (#3203)

### ⚡ Performance

- Semantic scan materialises each revision once per process, not per request (#3185)

### ⚙️ Miscellaneous Tasks

- Release 0.5.147 (#3186)

## [0.5.146] - 2026-09-13

### 🚀 Features

- Onboarding — staff-created orgs with a Default workspace, and a just-up path for agents to verify changes (#3154)
- Frontline roster is the tablet's store; kiosks carry an idle timeout (#3173)
- Sessions last 30 days, so oxyc login stays signed in for a month (#3179)

### 🐛 Bug Fixes

- *(custom-apps)* Publish refuses to move an app to another workspace (#3170)
- Admin app create and move refuse a workspace outside the app's org (#3174)
- *(custom-apps)* Publish rejects a bundle missing declared function artifacts (#3172)
- *(cli)* Oxy-app.json environments target is optional and a broken manifest is an error (#3171)
- *(custom-apps)* Ctx.storage delete and copy require storage.write (#3169)
- Custom-apps boundary sanctions the shared workspace-in-org seam — main is red (#3178)
- Custom-app warehouse writes — tag beside the SQL, tested on real engines, paged when they break (#3168)
- Observability retries its ClickHouse store instead of disabling span capture for the process lifetime (#3183)

### 🚜 Refactor

- Share the workspace-in-org predicate across publish and admin (#3175)
- Move oxy's HTTP-client commands to oxyc (#3163)

### ⚡ Performance

- *(custom-apps)* Launcher card images cached per build, warn on oversized art (#3180)
- *(custom-apps)* Launcher card art is WebP, 1280x640 — scaffold writes it (#3182)

### ⚙️ Miscellaneous Tasks

- Claude config — grouped permissions, extracted hooks, auto-mode rules (#3176)
- Release 0.5.146 (#3167)

## [0.5.145] - 2026-09-11

### 🚀 Features

- Peer cohorts — reach-scoped cohort endpoint over airlayer #116 (#3129)
- Platform debuggability — spans for queued work, json-only stderr, causes on failed requests (#3155)

### 🐛 Bug Fixes

- Custom-app functions — a ClickHouse INSERT carries its audit trailer in front, not behind (#3158)
- Custom-app secrets imports WorkspaceAdmin once — main does not compile (#3164)

### ⚙️ Miscellaneous Tasks

- Release 0.5.145 (#3156)

## [0.5.144] - 2026-09-10

### 🚀 Features

- Custom-app webhooks — the platform verifies the sender, the manifest declares the secret (#3137)
- Custom-app secrets — a write path, and a panel that says what is missing (#3150)

### 🐛 Bug Fixes

- Router health probe is a metric, not 67% of the log volume (#3149)
- Serve execute_sql's sql_file from the compile boundary (#3151)

### 💼 Other

- *(deps)* Bump softprops/action-gh-release from 3.0.2 to 3.0.3 (#3143)
- *(deps)* Bump lewagon/wait-on-check-action from 1.8.1 to 1.9.1 (#3144)
- *(deps-dev)* Bump the dev-npm-major-dependencies group across 2 directories with 1 update (#3148)
- *(deps)* Bump the prod-npm-major-dependencies group across 1 directory with 2 updates (#3147)

### ⚙️ Miscellaneous Tasks

- Local airhouse stack tracks image 0.1.48 (#3139)
- Release 0.5.144 (#3138)

## [0.5.143] - 2026-09-09

### 🚀 Features

- Custom apps sign out — links.login on the shell context, signOut() in the SDK (#3135)
- *(sp_api)* Bump airway to 0.1.41 and reach the Vendor Central reports (#3134)

### ⚙️ Miscellaneous Tasks

- Release 0.5.143 (#3136)

## [0.5.142] - 2026-09-08

### 🚜 Refactor

- Close the old-executor retirement loose ends (dead telemetry, runs sweep, renames, checkpoints drop) (#3123)

### ⚙️ Miscellaneous Tasks

- Release 0.5.142 (#3133)

## [0.5.141] - 2026-09-08

### 🐛 Bug Fixes

- Http spans — only the served probe paths are silent, a failing probe says so, one probe list (#3128)
- Workspace health reads the semantic model through the compile boundary (#3124)
- Workspace health — anomalies no longer decide the verdict (#3126)
- Logs — SDK and AWS targets always suppressed, per-tick lines to debug, the alerter warns once an hour per workspace (#3131)
- Logs — throttle state in AlertState, prefix-honest noisy list, product store gets the same suppressions (#3132)

### ⚙️ Miscellaneous Tasks

- Release 0.5.141 (#3130)

## [0.5.140] - 2026-09-08

### 🚀 Features

- Llm calls — OpenTelemetry GenAI semconv on every model-call span, content capture opt-in, tenant context (#3119)
- Custom-app functions — the host is the audit record for every OLTP and Airhouse write (#3121)
- Audit log — append-only at the database, chain heads anchored hourly to S3 Object Lock (#3122)

### 🐛 Bug Fixes

- Http spans — readiness, liveness and health probes get no span and no log line (#3127)

### 🚜 Refactor

- Drop the execute module, relocate live utils to exec_runtime (Phase 4c) (#3070)

### 📚 Documentation

- Custom-app function observability — the Workers direction, gaps and five slices (#3125)

### ⚙️ Miscellaneous Tasks

- Release 0.5.140 (#3120)

## [0.5.139] - 2026-09-07

### 🚀 Features

- The operating graph — places, positions, assignments, reach, and Place in the semantic model (slices one to three) (#3113)
- Org settings before a workspace exists — the crew first, and a settings deep link (#3114)
- Platform telemetry — OTLP traces + logs to ClickStack/HyperDX, flat JSON logs, semconv HTTP spans (#3115)
- Custom-app functions — one trace per invocation, from the browser click to the warehouse query (#3118)

### 📚 Documentation

- Custom-app function telemetry on the platform trace — design (#3117)

### ⚙️ Miscellaneous Tasks

- Release 0.5.139 (#3116)

## [0.5.138] - 2026-09-07

### 🚀 Features

- Custom-app function logs reach observability, and one request id (#3095)
- Derive custom-app availability from real traffic, and make logs durable (#3096)
- Open the prod image-bump PR at release time, and announce the deploy (#3098)
- The three platform gaps custom apps kept hitting — people, frontline, migrations (#3099)
- A frontline worker can be suspended and reinstated (#3100)
- The directory names whoever can reach the app, crew included (#3101)
- Authz — the custom-app data plane is a workspace, and the crew can invoke functions (#3102)
- A tracked event names the app it belongs to (#3104)
- Crew sign-in — a PIN works only on an enrolled kiosk, and the login page offers it (#3106)
- Crew section — a manager enrols workers, grants apps, resets PINs and enrols kiosks from Settings (#3111)
- Metric-tree scenario simulation (#2862)

### 🐛 Bug Fixes

- A frontline worker can be granted an app — from enrolment, or from the app's access settings (#3108)
- The enrol link is minted on the host the request arrived on (#3109)

### 💼 Other

- *(deps)* Update 25 npm dependencies to their latest minor/patch (#3088)
- Let sp_api accept a date-window backfill, and pin the release that can serve one (#3093)

### 🚜 Refactor

- Custom_apps_migrations is a directory — types, plan, apply (#3103)

### 📚 Documentation

- Comprehensive rewrite of `@oxy-hq/cli` README and maintainer guide (#3090)
- Comprehensive rewrite of `@oxy-hq/cli` README and maintainer guide (#3090)
- Refresh ownership matrix + CODEOWNERS (weekly) (#3112)

### 🧪 Testing

- Oxy-app tests — eleven top-level targets become one group and four folds (#3110)

### ⚙️ Miscellaneous Tasks

- Remove 2 draft docs
- @oxy-hq/sdk 2.11.0 (#3105)
- The SDK publish skips a version that is already on the registry (#3107)
- Release 0.5.138 (#3089)

## [0.5.137] - 2026-09-03

### 🐛 Bug Fixes

- *(observability)* Partition event tables by day, not month (#3085)

### ⚙️ Miscellaneous Tasks

- Release 0.5.137 (#3086)

## [0.5.136] - 2026-09-03

### 🐛 Bug Fixes

- Refuse `skills install` from a throwaway package cache, and smoke-test the compiled binary (#3082)

### ⚙️ Miscellaneous Tasks

- Release @oxy-hq/cli 0.2.0, and read `--version` from the manifest (#3084)
- Release 0.5.136 (#3083)

## [0.5.135] - 2026-09-03

### 🚀 Features

- Custom apps are installable — a synthesised web app manifest (#3051)
- Promote-after-migrate, and a user who has no email address (#3031)
- Frontline sign-in — a session that can name a user with no email (#3042)
- The assignment graph — locations, tenant roles, and work items (#3050)
- Notifications — the inbox, and the seam push plugs into (#3053)
- Chat — channels, messages, and cross-replica delivery (#3048)
- Chat channels can be created and joined (#3066)
- A real Web Push sender behind the Push seam (#3068)
- Interactive airway pipelines execute on the worker fleet, not the pod that accepted them (#3056)
- Oxyc — a TypeScript CLI replacing `oxy api`, with served route discovery (#3016)
- Ship oxyc as a self-contained binary with a one-line installer
- Serve the VAPID public key, so a browser can actually subscribe (#3079)

### 🐛 Bug Fixes

- Custom-app asset manifest doubled the mount prefix in every entry (#3054)
- A custom-app function could never write an airhouse-managed database (#3052)
- Main did not compile, and the OLTP app-delete guard named an unreachable remedy (#3071)
- *(observability)* Stop the span-drop warning amplifying under store outage (#3076)
- Point sdk package repository URLs at the real repo
- *(observability)* Retention TTL has never applied — DateTime64 is rejected (#3077)
- A custom-app function's HTTP status now reaches its caller (#3080)
- Oxyc routes --json help, and Link: rel="next" for the lists that paged silently (#3081)

### 💼 Other

- *(deps)* Bump docker/setup-buildx-action from 4.2.0 to 4.3.0 (#3072)
- *(deps)* Bump github/codeql-action/upload-sarif from 4.37.7 to 4.37.9 (#3073)

### 🚜 Refactor

- Delete the Executable trait, its last two impls off it (retirement, Phase 4b) (#3064)

### 📚 Documentation

- Rename "semantic layer" to "semantic model" in copy and docs (#3063)
- Custom apps — who a function's database connection runs as (#3069)
- Biweekly internal-docs distillation (#3058)
- Document oxyc usage now that @oxy-hq/cli is published (#3078)

### 🧪 Testing

- Assert the assignment graph's cross-tenant gates (#3067)

### ⚙️ Miscellaneous Tasks

- Release 0.5.135 (#3065)

## [0.5.134] - 2026-09-02

### 🚀 Features

- *(airway)* Wire the SP-API source kind (#3044)
- *(pipelines)* Add Amazon Selling Partner to the New Pipeline wizard (#3046)
- Oxy Functions can send binary, see the request, and verify signatures (#3032)
- Connect any OAuth provider from a custom app, Google Drive first (#3055)

### 🐛 Bug Fixes

- Make the semantic engine cache the only door, keyed on the layer actually read (#3037)
- Retire orphaned runs and starved pollers that exhausted the Postgres pool (#3059)
- Key the semantic layer cache on the source it was read from (#3036)
- Retire path-less-workspace runs too, and make the transport contract say so (#3062)

### 🚜 Refactor

- Oxy-semantic drops 2,341 lines nothing calls (#3033)
- One crate owns the airlayer boundary, not nine (#3034)
- Delete the dead ExecutableBuilder pipeline, checkpoint storage & legacy run-dispatcher (retirement, Phase 4a) (#3043)
- Drop oxy-semantic's last three unreachable parser helpers (#3049)

### 📚 Documentation

- Update product-context.md from recent changelogs (#3041)
- Refresh ownership matrix + CODEOWNERS (weekly) (#3039)

### ⚙️ Miscellaneous Tasks

- Remove weekly health review workflow
- Add scripts/conn-leak, a read-only detector for Postgres pool exhaustion (#3060)
- Release 0.5.134 (#3045)

## [0.5.133] - 2026-08-31

### 🚀 Features

- Oxy worker drives runs (Phase 1) — additional driver, direct-drive untouched (#3014)
- The admin app view is a URL, and the preview stops eating the Back button (#3024)

### 🐛 Bug Fixes

- The collapse step matched a bot login GraphQL never returns (#3026)
- Deliver live events across pods, not just in-process (#2823)

### 🚜 Refactor

- Peel the eval crate off the old executor pipeline (retirement, Phase 2) (#3006)
- Relocate execute::types to oxy::exec_types (retirement, Phase 3) (#3025)

### 📚 Documentation

- Uploaded reports are the second non-re-extractable source (#3029)
- A durable bronze of files is not automatically replayable (#3040)

### ⚡ Performance

- Let bundles read pre-aggregations, and stop scanning system.columns on every query (#3013)

### ⚙️ Miscellaneous Tasks

- Collapse superseded Claude review comments (#3022)
- Scope the review bot to the PR diff and its side effects (#3027)
- *(airway)* Bump to 0.1.37 — filesystem OOM fix, postgres TLS, SP-API (#3030)
- Release 0.5.133 (#3023)

## [0.5.132] - 2026-08-28

### 🐛 Bug Fixes

- Ctx.tx and ctx.oltp errors said "db error" and nothing else (#3017)
- A custom app opens in its own tab, and can actually be driven there (#3020)

### 💼 Other

- *(deps)* Bump rui314/setup-mold from 9c9c13bf4c3f1adef0cc596abc155580bcb04444 to 7e4f20ad28a2e8ca6fd0892ccf72e2abb706b9c3 (#3009)
- *(deps)* Bump astral-sh/setup-uv from 9.0.0 to 10.0.1 (#3008)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 8 updates (#3011)
- *(deps)* Bump the prod-npm-minor-dependencies group across 2 directories with 11 updates (#3010)

### 🚜 Refactor

- Make the working copy a capability, and absence loud (#2822)

### ⚙️ Miscellaneous Tasks

- Release 0.5.132 (#3012)

## [0.5.131] - 2026-08-26

### 🚀 Features

- Derive an uploadable source's landing zone instead of declaring it (#2992)
- Generate HTTP route catalog from router source at build time (#2999)
- Let a schedule carry variables, and stop the form erasing them (#3005)
- Make pre-aggregation work across the fleet, and surface it in the factory (#2989)
- Per-org OLTP Postgres — provisioning, writer isolation, and the admin console (#2851)

### 🐛 Bug Fixes

- Stop a semantic query silently answering from the wrong warehouse (#2979)
- Render semantic pre-aggregations from the declaration, not the worker (#2988)
- Close the second review pass on the derived landing zone (#2998)

### 💼 Other

- Pin airway to the 0.1.34 tag (#2995)

### 🚜 Refactor

- Extract onboarding into a sibling crate + build the workspace seam (#2996)
- Begin retiring the old executor — plan + eval target on agentic (#3003)

### ⚙️ Miscellaneous Tasks

- *(airway)* Bump to 0.1.35 — keyless children and employee propagation (#3000)
- Release 0.5.131 (#2997)

## [0.5.130] - 2026-08-24

### 🚀 Features

- Google_sheets source for airway (#2945)
- External liveness endpoint for a published custom app (#2968)
- Custom-app user identity — ctx.user profile/role/teams, and role capture in usage tracking (#2966)
- An admin console for the Airhouse fleet (#2970)
- Show who is viewing the seeded starter app (#2975)
- Make the Airhouse console answer the question it was opened for (#2976)
- Custom apps that load instantly, and report how they're used (#2983)

### 🐛 Bug Fixes

- Compile with --no-default-features by ungating the custom-app function seam (#2960)
- Stop the analytics agent answering confidently from the wrong rows (#2969)
- Teach oxy's MeasureType the two aggregations airlayer already knows (#2987)
- Web-app chat panel state leaking across workspace switches (#2974)
- Agentic runner resolves snapshot refs via aria-ref locator (#2990)
- Thinking config still targets the Claude 4 API (#2986)

### 💼 Other

- Drop V8 under --no-default-features by flipping github's oxy-app dep (#2972)
- Bump pnpm dependencies to their latest major versions (#2965)
- Bump cargo dependencies to their latest major versions (#2977)

### 🚜 Refactor

- Remove redundant rustdoc and banner decoration lines (#2964)
- Streamline LLM configuration descriptions in JSON schemas
- Extract partner-console into a sibling crate (oxy-api-partner-console) (#2978)

### 📚 Documentation

- Refresh ownership matrix + CODEOWNERS (weekly) (#2993)
- Update product-context.md from recent changelogs (#2994)

### ⚡ Performance

- *(build)* Composition inversion + opt-in dynamic linking for a faster dev loop (#2961)

### ⚙️ Miscellaneous Tasks

- Run every test job on warp arm64, and keep agentic tests off the public mirror (#2967)
- Harden Playwright browser setup against apt mirror flakiness (#2971)
- Make dependency upgrades verifiable instead of hopeful (#2980)
- Release 0.5.130 (#2963)

## [0.5.129] - 2026-08-20

### 🐛 Bug Fixes

- Workspace metric-tree 500s on the serve fleet (#2946)

### 💼 Other

- Pin airway to the 0.1.33 tag (#2950)
- *(deps)* Bump Swatinem/rust-cache from e18b497796c12c097a38f9edb9d0641fb99eee32 to f0d9c3887740aee45f6153b24b3a6b815192ec16 (#2956)
- *(deps)* Bump github/codeql-action/upload-sarif from 4.37.0 to 4.37.7 (#2955)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 5 updates (#2958)

### 🚜 Refactor

- Remove restating comments across crates and web-app (follow-up to #2954) (#2959)

### ⚙️ Miscellaneous Tasks

- Remove redundant inline comments throughout codebase (#2954)
- Release 0.5.129 (#2951)

## [0.5.128] - 2026-08-19

### 🚀 Features

- *(ubereats)* Report upload UI, with the bucket kept server-side (#2942)

### ⚙️ Miscellaneous Tasks

- Release 0.5.128 (#2947)

## [0.5.127] - 2026-08-18

### 🚀 Features

- Make ClickHouse the sole observability backend (#2676)
- Anomaly inbox — action feedback, paging, batch triage (#2914)
- Dev-only sign-in bypass for browser automation (#2933)
- *(airway)* Bump to 0.1.30 and wire the ubereats source (#2937)
- *(airway)* Wire the NetSuite source (#2939)
- Ctx.tx() — atomic multi-statement writes for Oxy Functions (#2944)

### 🐛 Bug Fixes

- Raise the delegation suspend timeout to 4h, sized from measured runs (#2929)

### 💼 Other

- Bump airway 0.1.28 -> 0.1.29 for delete-by-parent on Merge children (#2932)

### 📚 Documentation

- Re-anchor two observability comments left pointing at removed backends (#2931)
- Update product-context.md from recent changelogs (#2941)
- Refresh ownership matrix + CODEOWNERS (weekly) (#2940)
- Aim the PR template's comprehension check at design decisions (#2936)
- *(healthcheck)* Stop recommending /health as a liveness probe (#2943)

### ⚡ Performance

- Seed a fresh checkout's target/ from a warm one (cold build 418s -> ~61s) (#2935)

### 🧪 Testing

- Name the lost claim, and write down why the queue tests are fragile (#2934)

### ⚙️ Miscellaneous Tasks

- Release 0.5.127 (#2930)

## [0.5.126] - 2026-08-13

### 🐛 Bug Fixes

- Keep a suspended task's heartbeat alive so the reaper can't re-run it (#2927)

### 💼 Other

- *(deps)* Bump the prod-npm-major-dependencies group across 2 directories with 1 update (#2925)
- Bump airway 0.1.27 -> 0.1.28 for journal_entries + the Replace-child fix (#2926)

### ⚙️ Miscellaneous Tasks

- Upgrade deps
- Release 0.5.126 (#2928)

## [0.5.125] - 2026-08-13

### 🐛 Bug Fixes

- Stop the hourly SIGSEGV crash loop in the workspace-health smoke pass (#2916)

### 💼 Other

- Bump airway 0.1.26 -> 0.1.27 for the merge dedup + time_entries cursor lag (#2920)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 1 update (#2924)
- *(deps)* Bump sigstore/cosign-installer from 3.9.1 to 4.1.2 (#2922)
- *(deps)* Bump slackapi/slack-github-action from 3.0.3 to 4.0.0 (#2921)

### ⚙️ Miscellaneous Tasks

- Release 0.5.125 (#2919)

## [0.5.124] - 2026-08-12

### 🚀 Features

- Adopt airway 0.1.24 (#2883)
- *(video-poc)* Dedicated audio role + audio-capture stall watchdog + verdict log (#2912)
- Read-only QuickBooks token custody for airway pipelines (#2913)
- Adopt Sea-ORM 2.0 typed COLUMN + dependency upgrades (#2911)

### 🐛 Bug Fixes

- Make an unresolvable airway pipeline_ref retryable, not caller error (#2906)
- Gate the Airway nav entry on the capability its endpoint uses (#2909)
- Stop Home auto-loading GitHub onboarding (and its IdeOnly probe) (#2908)

### 💼 Other

- Bump airway 0.1.25 -> 0.1.26 for the Toast orders restatement window (#2917)

### 🚜 Refactor

- Restructure PR template for clarity and reviewer guidance (#2918)

### ⚙️ Miscellaneous Tasks

- Upgrade sea-orm to 2.0 and sqlx to 0.9 (#2900)
- Migrate workflow telemetry action to cilium fork (#2910)
- Release 0.5.124 (#2907)

## [0.5.123] - 2026-08-11

### 🚀 Features

- Resolve airway admission from per-source-kind config (#2864)
- Add the /admin/airway admission policy surface (#2875)
- *(queue)* Delayed visibility + airway single-flight redesign — serialize instead of reject (#2902)
- Custom-app asset lifecycle — retention, quotas, metering, seed + admin Storage tab (#2870)
- Airway contract consumer + deployment tier (#2881)

### 🐛 Bug Fixes

- *(video-poc)* Plumb UPSELL_CAMERAS through the edge install + compose (#2903)
- Read airway pipeline YAML from the compile boundary (#2876)
- Apply airway admission to automation-dispatched runs (#2880)

### ⚙️ Miscellaneous Tasks

- Release 0.5.123 (#2901)

## [0.5.122] - 2026-08-10

### 🚀 Features

- *(airway)* Upgrade to 0.1.23 and enforce contract admission (stage 1) (#2853)

### 🐛 Bug Fixes

- Three single-flight lease gaps found on dev (#2887)

### ⚙️ Miscellaneous Tasks

- Upgrade deps
- Update dependencies (#2899)
- Release 0.5.122 (#2897)

## [0.5.121] - 2026-08-10

### 🚀 Features

- Platform standing becomes a capability grant, not a boolean (#2873)
- *(cameras)* Add nullable label column to oxy_cam_events (#2849)
- *(video-poc)* Upsell-detection feasibility POC + design spec (#2847)
- Airway single-flight lease — one run per pipeline per workspace (#2861)
- Global admins can delegate app operators, bounded by may_delegate (#2884)
- *(video-poc)* Wire upsell audio detection into the edge worker (Phase 2) (#2886)
- *(video-poc)* Report upsell AudioReader liveness via a health loop (#2889)

### 🐛 Bug Fixes

- *(edge)* Stop phantom annotation boxes — .predict() not .track() (#2860)
- Blank page on back-navigation from a custom app (#2863)
- Worker /metrics queue-depth query selected a nonexistent column (#2877)
- Don't serve Oxy Functions as assets; warn on untraceable app builds (#2879)
- *(video-poc)* Center-anchor zone counting + relax congestion capture (#2888)
- *(monitors)* Band gate survives contamination, severity ranks on headroom, cohorts group a chain-wide drop (#2859)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 10 updates (#2869)
- *(deps)* Bump taiki-e/install-action from 2.83.1 to 2.85.7 (#2867)
- *(deps)* Bump astral-sh/setup-uv from 7.6.0 to 9.0.0 (#2866)

### 📚 Documentation

- Record the ses:SendRawEmail deploy prerequisite (#2855)
- Update product-context.md from recent changelogs (#2896)
- Refresh ownership matrix + CODEOWNERS (weekly) (#2895)

### ⚡ Performance

- Publish-time brotli and zero per-asset DB queries on the customer-apps serve plane (#2878)
- Cut oxy-app test-suite cost — 31 test binaries to 5, per-run schema template (#2891)
- Group the remaining crates' integration tests into one binary each (#2893)

### ⚙️ Miscellaneous Tasks

- Remove the cargo-deny supply-chain job (#2874)
- Weekly health review — 2026-08-10 (#2892)
- Release 0.5.121 (#2856)

## [0.5.120] - 2026-08-04

### 🐛 Bug Fixes

- Settings sections a Member can't use no longer appear (#2848)
- Custom-app email attachments arrive corrupt because SES emitted 7bit (#2852)

### ⚙️ Miscellaneous Tasks

- Release 0.5.120 (#2850)

## [0.5.119] - 2026-08-03

### 🚀 Features

- *(cameras)* Expose clip-playback URL on the external API surface (#2830)
- *(edge)* Annotate congestion clips with zone, tracked boxes, live count (#2841)
- *(workspace-health)* Make health checks opt-in per workspace (#2838)
- *(custom-apps)* Team-based app visibility with org, admin and partner controls (#2836)

### 🐛 Bug Fixes

- *(custom-apps)* Make email attachments actually sendable from a function (#2842)
- *(reconcile)* Surface the compared window, document the sub-grain freshness cliff (#2821)
- *(anomalies)* Separate causal, offsetting, and mechanical drivers in explain (#2834)

### 📚 Documentation

- Biweekly internal-docs distillation (#2840)
- Add customer-apps publishing quickstart guide (#2843)
- Update product-context.md from recent changelogs (#2846)
- Refresh ownership matrix + CODEOWNERS (weekly) (#2845)

### ⚙️ Miscellaneous Tasks

- Weekly health review — 2026-08-03 (#2844)
- Release 0.5.119 (#2835)

## [0.5.118] - 2026-07-30

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 8 updates (#2827)
- *(deps)* Bump anthropics/claude-code-action from 1.0.174 to 1.0.183 (#2825)
- *(deps)* Bump actions/checkout from 7.0.0 to 7.0.1 (#2824)
- *(deps)* Bump prod npm minors + jsdom to latest (consolidates #2826, #2828) (#2831)

### 🚜 Refactor

- *(custom-apps)* Repoint authz imports at oxy-server-authz (6→4 seams) (#2804)
- *(custom-apps)* Invert the OxyProjectContext consumption behind a trait (#2803)

### 📚 Documentation

- Establish team ownership matrix and CODEOWNERS (#2833)

### ⚙️ Miscellaneous Tasks

- Release 0.5.118 (#2829)

## [0.5.117] - 2026-07-29

### 🚀 Features

- *(monitors,reconcile)* Timezone-aware windows + freshness watermark (#2811)

### 🐛 Bug Fixes

- *(webhooks)* Resolve the Toast integration from the compile boundary (#2816)
- *(git)* Never fall back to the host machine's git credentials (#2818)
- *(health)* Re-alert while a workspace stays unhealthy, link to its Health tab (#2812)
- *(workspaces)* Report an unmaterialised working copy as a transient 503 (#2814)

### ⚙️ Miscellaneous Tasks

- *(skills)* Reconcile knowledge cards with skills@0c51d931 (#2815)
- Release 0.5.117 (#2817)

## [0.5.116] - 2026-07-28

### 🚀 Features

- *(world-model)* Opportunity sizing — sized segments, recursive drill & drivers on measures (+ airlayer rate-based additive sizing #78) (#2715)

### 🐛 Bug Fixes

- *(edge)* Reach MediaMTX playback by service name, not 127.0.0.1 (#2810)
- *(fleet)* Carry public host across the ide proxy hop (#2813)

### 🚜 Refactor

- *(cameras)* Move clip S3 env to OXY_CAMERAS_CLIPS_S3_* namespace (#2801)

### ⚙️ Miscellaneous Tasks

- Release 0.5.116 (#2809)

## [0.5.115] - 2026-07-27

### 🚀 Features

- *(cameras)* Evidence clips — edge congestion detector + server persistence (+ ByteTrack) (#2796)
- *(api)* Expose anomaly scan + explain on the external API surface (#2798)

### 🐛 Bug Fixes

- *(fleet)* Pin /semantic/world-model routes IdeOnly (#2806)

### 📚 Documentation

- Warehouse decision record + internal-docs distillation & biweekly upkeep workflow (#2793)
- Medallion architecture + video-analytics data schema designs (#2752)
- Update product-context.md from recent changelogs (#2802)

### ⚙️ Miscellaneous Tasks

- Weekly health review — 2026-07-27 (#2800)
- Release 0.5.115 (#2799)

## [0.5.114] - 2026-07-27

### 🚀 Features

- Workspace smoke test as a health-monitoring dimension (#2704)

### 🐛 Bug Fixes

- Make anomaly explain seasonality- and segment-aware (#2770)
- Compile semantic queries from the boundary, not the working copy (#2795)

### 🚜 Refactor

- *(custom-apps)* Invert the projects::query seam behind a trait (#2789)

### 🧪 Testing

- *(custom-apps)* Pin the surface's module boundary with a source-scan test (#2784)

### ⚙️ Miscellaneous Tasks

- Release 0.5.114 (#2794)

## [0.5.113] - 2026-07-26

### 🚀 Features

- *(admin)* Quick-create org + onboard owner; onboarding org switcher (never blocked) (#2792)
- Assume an org's role in one click from the admin app page (#2782)
- Make admin app-detail dossier dockable and denser (#2783)
- *(cli)* Oxy assume (assume-role) + --env accepts a pasted URL (#2791)

### 🐛 Bug Fixes

- *(create-oxy-app)* Scaffold a custom app, not a backend project (#2769)
- *(custom-apps)* Close two publish P0s + three silent-publish P1s (#2790)
- *(invitations)* A lapsed invite permanently blocks re-inviting that address (#2788)

### 🚜 Refactor

- *(project.yml)* Update project configuration for serena

### 📚 Documentation

- Restructure IA around World Model, Agentic Intelligence, and the SDK (#2736)
- *(custom-apps)* Platform gap analysis + safe diagnosability/cache fixes (#2787)

### ⚙️ Miscellaneous Tasks

- *(create-oxy-app)* Release 0.4.0 (#2781)
- Cargo cliipy and fmt
- Release 0.5.113 (#2780)

## [0.5.112] - 2026-07-24

### 🚀 Features

- *(authz)* Explain the staff assume-role 403 instead of denying opaquely (#2777)

### 🐛 Bug Fixes

- *(shell)* Drop the workspace-tile fill behind a real logo (#2771)
- *(workspace-health)* Stop the health check counting its own eval runs (#2776)

### 🚜 Refactor

- *(authz)* Extract oxy-server-authz crate (+ widen the security-boundary test) (#2772)

### ⚙️ Miscellaneous Tasks

- *(claude)* Allow kubectl without a per-call prompt (#2778)
- Release 0.5.112 (#2775)

## [0.5.111] - 2026-07-24

### 🚀 Features

- *(customer-apps)* Asset store (ctx.storage), email attachments, and per-app roles (#2768)

### 🚜 Refactor

- Rename "customer apps" → "custom apps" (unify the two names) (#2774)

### ⚙️ Miscellaneous Tasks

- Release 0.5.111 (#2773)

## [0.5.110] - 2026-07-23

### 🚜 Refactor

- *(app)* Rung-1 module splits of oxy-app god files (batch 2) (#2761)

### ⚙️ Miscellaneous Tasks

- Upgrade dependencies (apache-arrow, elkjs, testing-library) (#2766)
- Release 0.5.110 (#2767)

## [0.5.109] - 2026-07-23

### 🚀 Features

- Universalize the customer-app shell (sdk 2.5.0) (#2687)

### 🐛 Bug Fixes

- Surface anomaly segments and scan failures in the Insights Inbox (#2758)

### 💼 Other

- *(deps)* Bump softprops/action-gh-release from 3.0.1 to 3.0.2 (#2763)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 10 updates (#2765)
- *(deps)* Bump pnpm/action-setup from 5.0.0 to 6.0.9 (#2762)

### 🚜 Refactor

- *(app)* Rung-1 module splits of oxy-app god files (batch 1) (#2753)

### ⚙️ Miscellaneous Tasks

- Update dependencies in TypeScript SDK and web app
- Release 0.5.109 (#2759)

## [0.5.108] - 2026-07-22

### 🚀 Features

- *(agentic)* Check_data_freshness tool + preserve view meta through the shim (#2717)
- *(customer-apps)* Send email from Oxy Functions via ctx.email.send (#2740)
- *(runtime)* Worker eviction safety for the durable task queue (#2743)
- *(cli)* Restore oxy test for .test.yml files (#2749)
- Airway automation task type + trusted-load-completion consumption (#2747)
- Sdk shell universalization — @oxy-hq/sdk/shell + backend (#2745)
- *(models)* Add openai_compat vendor and honor explicit llm.vendor (#2751)

### 🐛 Bug Fixes

- Make world model, semantic query, and metric tree IDE surfaces branch-aware (#2750)
- *(ide)* Stop reporting false workspace sync/compile status (#2754)
- Handle non-release tags in version bump script (#2756)

### 💼 Other

- *(deps)* Bump the prod-npm-minor-dependencies group across 2 directories with 2 updates (#2728)

### 🚜 Refactor

- *(app)* Decompose oxy-app by forcing function (supersedes #2739) (#2748)

### ⚙️ Miscellaneous Tasks

- *(sdk)* Release @oxy-hq/sdk 2.3.0 (/email subpath) (#2742)
- Expand agentic autofix scope: P0/P1 fixes + P3 refactors, add test coverage (#2755)
- Release 0.5.108 (#2737)

## [0.5.107] - 2026-07-18

### 🚀 Features

- *(partner)* Partner distribution platform + oxy proxy local-dev (#2710)
- *(cameras)* Route dashboard reads to the analytics DP pool (#2733)
- *(authz)* [**breaking**] Unify authorization behind one model (enforcing) (#2730)
- *(seed)* Deploy an example customer app and test the seed against a real DB (#2734)

### 🐛 Bug Fixes

- *(cameras)* Rebuild the tenant airhouse client when its driver dies (#2729)
- *(cameras)* Stop retrying a rejected ingest batch forever (#2732)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 2 updates (#2727)

### ⚙️ Miscellaneous Tasks

- Update dependencies across multiple packages
- Release 0.5.107 (#2726)

## [0.5.106] - 2026-07-16

### 💼 Other

- *(deps)* Bump actions/setup-node from 6.4.0 to 7.0.0 (#2720)
- *(deps)* Bump anthropics/claude-code-action from 1.0.171 to 1.0.174 (#2721)

### ⚙️ Miscellaneous Tasks

- Release 0.5.106 (#2724)

## [0.5.105] - 2026-07-15

### 🐛 Bug Fixes

- *(observability)* Render ClickHouse trace timestamps with %i, not %M (#2718)

### ⚙️ Miscellaneous Tasks

- Release 0.5.105 (#2719)

## [0.5.104] - 2026-07-15

### 🚀 Features

- Detect new deploys and recover stale-chunk route errors (#2716)

### 🐛 Bug Fixes

- Deleted-workspace health-check DLQ pile-up + default cadence to 1h (#2714)

### 📚 Documentation

- Update product-context.md from recent changelogs (#2712)

### ⚙️ Miscellaneous Tasks

- Weekly health review — 2026-07-13 (#2711)
- Release 0.5.104 (#2713)

## [0.5.103] - 2026-07-12

### 🚀 Features

- Admin apps cockpit + Access-tab revamp (#2700)
- Oxy Function Jobs — a Kestra subset on the orchestrator (extends #2685) (#2702)
- *(observability)* ClickHouse execution rollup + technical UI + local stack (#2698)
- *(observability)* Theme 3 traces console — search, ranges, live-tail, table, compare (#2706)

### 🐛 Bug Fixes

- *(db)* Drop oxydb pool min_connections 20→2, make bounds env-configurable (#2703)
- *(onboarding)* Resolve readiness LLM-key presence from the secret store (#2705)
- *(observability)* Harden trace serving + guard invalid-date crash (#2709)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-major-dependencies group across 2 directories with 1 update (#2696)

### ⚙️ Miscellaneous Tasks

- Implement weekly architecture & health review fixes (P0–P4) (#2707)
- Unified Weekly Health Review workflow (+ restore dev .env.airhouse/.clickhouse) (#2708)
- Release 0.5.103 (#2701)

## [0.5.102] - 2026-07-09

### 🚀 Features

- *(airhouse)* Per-workspace catalog-index toggle + honor untyped on execute_sql_query (#2688)
- Scheduled Oxy Functions (cron-triggered background functions + ctx.secrets.set) (#2685)

### 🐛 Bug Fixes

- Reconcile raw-sql checks resolve non-airhouse warehouses (#2690)

### 💼 Other

- *(deps)* Bump lewagon/wait-on-check-action from 1.8.0 to 1.8.1 (#2693)
- *(deps)* Bump the prod-npm-minor-dependencies group across 2 directories with 21 updates (#2694)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 10 updates (#2695)

### ⚙️ Miscellaneous Tasks

- *(sdk)* Bump @oxy-hq/sdk to 2.2.0 (#2692)
- Release 0.5.102 (#2691)

## [0.5.101] - 2026-07-08

### 🚀 Features

- *(airway)* Reset-schema (drop tables + clear stored schema) (#2666)
- *(ide-db)* Group Database sidebar by schema + drop schema/table (#2660)
- Admin custom-apps management revamp + unified app icon/art (#2689)
- World-model graph drill-down, breakdowns, and filter counts (#2684)

### ⚙️ Miscellaneous Tasks

- Release 0.5.101 (#2686)

## [0.5.100] - 2026-07-07

### 🚀 Features

- Revamp admin custom-apps into a manageable deployment-platform UI (#2682)

### ⚙️ Miscellaneous Tasks

- Release 0.5.100 (#2683)

## [0.5.99] - 2026-07-06

### 🚀 Features

- Harden airhouse observability — day partitioning + snapshot expiry (#2679)

### 🐛 Bug Fixes

- Observability airhouse poisoned-session recovery + bounded traces query (#2674)
- Flush observability spans every 30s instead of every second (#2677)

### 📚 Documentation

- Update product-context.md from recent changelogs (#2678)

### ⚙️ Miscellaneous Tasks

- Release 0.5.99 (#2675)

## [0.5.98] - 2026-07-06

### 🚀 Features

- Reconcile generalize to actual/expected operands + oxy/external split (#2661)

### 📚 Documentation

- Add CLI installation guide (#2673)

### ⚙️ Miscellaneous Tasks

- Update docs domain
- Cargo fmt and build
- Release 0.5.98 (#2670)

## [0.5.97] - 2026-07-05

### 🚀 Features

- *(airway)* Reset-in-place retry + run-scoped resume state (P1-P2c) (#2662)

### 📚 Documentation

- Optimize CLAUDE.md setup for agents (#2667)

### ⚡ Performance

- Customer-apps serve + data-plane wins (lean, stacked on Functions) (#2634)

### ⚙️ Miscellaneous Tasks

- Weekly auto-fix 2026-07-05 (#2669)
- Release 0.5.97 (#2665)

## [0.5.96] - 2026-07-04

### 🚀 Features

- Add Oxy Functions — edge-style TypeScript handlers in customer apps (#2521)

### ⚙️ Miscellaneous Tasks

- Release 0.5.96 (#2663)

## [0.5.95] - 2026-07-03

### 🚀 Features

- *(airway)* Generic resumable chunked backfill + coverage (#2644)

### 🐛 Bug Fixes

- *(customer-apps)* Wire project-scoped secrets into build_project_context (#2659)

### 💼 Other

- *(deps)* Bump the prod-npm-minor-dependencies group across 2 directories with 28 updates (#2650)
- *(deps)* Bump crate-ci/typos from 1.47.2 to 1.48.0 (#2649)

### ⚙️ Miscellaneous Tasks

- Release 0.5.95 (#2658)

## [0.5.94] - 2026-07-02

### 🚀 Features

- App publish tokens for machine auth (publish + read scoped) (#2655)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 10 updates (#2656)
- *(deps-dev)* Bump the dev-npm-major-dependencies group across 2 directories with 1 update (#2652)

### ⚙️ Miscellaneous Tasks

- Release 0.5.94 (#2657)

## [0.5.93] - 2026-07-02

### 🚀 Features

- *(automation)* Add `http_request` workflow task type (#2643)
- Sdk streamline customer-app launcher-card screenshots (#2654)

### ⚙️ Miscellaneous Tasks

- Add scripts + docs to connect to cloud airhouse (#2632)
- Exclude scripts/airhouse from push
- Release 0.5.93 (#2653)

## [0.5.92] - 2026-07-01

### 🚀 Features

- Workspace health monitoring (per-workspace checks + reconciliation) (#2637)

### 🐛 Bug Fixes

- Generalize large-query result guards beyond ClickHouse (#2641)

### 📚 Documentation

- Update installation URLs to use new domain for edge and stable releases

### ⚙️ Miscellaneous Tasks

- Release 0.5.92 (#2642)

## [0.5.91] - 2026-06-29

### 🐛 Bug Fixes

- Scope serve port env vars (OXY_HTTP_PORT) to dodge k8s service-link collision (#2639)

### 📚 Documentation

- Update product-context.md from recent changelogs (#2638)

### ⚙️ Miscellaneous Tasks

- Release 0.5.91 (#2640)

## [0.5.90] - 2026-06-29

### 🚀 Features

- Configurable dev ports + oauth bounce proxy for multi-instance local dev (#2630)
- Admin Tenant 360 investigation cockpit (#2627)

### 🐛 Bug Fixes

- Redirect unknown org-subdomain hosts to the app host (#2628)
- Stop unbounded ClickHouse IDE queries from OOM-killing the pod (#2636)
- Web-app world model loading state (#2633)

### ⚙️ Miscellaneous Tasks

- Release 0.5.90 (#2635)

## [0.5.89] - 2026-06-28

### 🐛 Bug Fixes

- Agentic disable analytics-to-builder auto-delegation (#2625)

### ⚙️ Miscellaneous Tasks

- Release 0.5.89 (#2626)

## [0.5.88] - 2026-06-27

### 🐛 Bug Fixes

- Web-app reset semantic Explorer state when switching view/topic (#2620)
- Let operators view any tenant's thread from admin explorer (#2622)
- Hydrate SPA auth from session cookie on org subdomains (#2624)

### ⚙️ Miscellaneous Tasks

- Release 0.5.88 (#2623)

## [0.5.87] - 2026-06-27

### ⚙️ Miscellaneous Tasks

- Bump airlayer to 0.3.4 (boolean filter typed literals) (#2618)
- Release 0.5.87 (#2621)

## [0.5.86] - 2026-06-27

### ⚙️ Miscellaneous Tasks

- Bump airlayer to 0.3.3 (default query row limit) (#2616)
- Release 0.5.86 (#2617)

## [0.5.85] - 2026-06-26

### 🚀 Features

- Demo world model + fix dark-mode zoom controls (#2615)

### 🐛 Bug Fixes

- *(compile-boundary)* Resolve semantic views/topics by file_path, not name (#2613)

### ⚙️ Miscellaneous Tasks

- Release 0.5.85 (#2614)

## [0.5.84] - 2026-06-25

### 🚀 Features

- Add org subdomain route for read-only access
- Web-app universal top bar, docked Ask panel, chat landing (#2597)

### 💼 Other

- *(deps)* Bump actions/checkout from 6 to 7 (#2610)
- *(deps)* Bump actions/cache from 5 to 6 (#2609)
- *(deps)* Bump the prod-npm-minor-dependencies group across 1 directory with 10 updates (#2611)

### ⚙️ Miscellaneous Tasks

- Cargo clippy and format codes
- Update deps
- Release 0.5.84 (#2608)

## [0.5.83] - 2026-06-24

### 🚀 Features

- *(world-model)* World Model graph — entity/measure visualization & instance drill-down (#2582)
- Org subdomain routing for select customer orgs (#2587)

### 🐛 Bug Fixes

- *(cameras)* Coalesce edge ingest writes to airhouse (one commit/window, not per-POST) (#2604)

### 🚜 Refactor

- Rename workflow/procedures to automation (#2593)

### 🧪 Testing

- Verify per-target init lock prevents duplicate pool slots (#2606)

### ⚙️ Miscellaneous Tasks

- Bump airway to 0.1.15 (#2607)
- Release 0.5.83 (#2605)

## [0.5.82] - 2026-06-24

### 🐛 Bug Fixes

- Ignore .worktrees/ locally so worktree creation never dirties main (#2598)

### ⚙️ Miscellaneous Tasks

- Bump airway to 0.1.14 (#2603)
- Release 0.5.82 (#2602)

## [0.5.81] - 2026-06-23

### 🐛 Bug Fixes

- Airhouse connection management — analytics connector pool + cameras reconnect flap-bound (#2596)

### ⚙️ Miscellaneous Tasks

- Release 0.5.81 (#2599)

## [0.5.80] - 2026-06-23

### 🐛 Bug Fixes

- Don't write oxy.log in cloud; bound it on local (#2591)
- Reuse persistent per-tenant Airhouse connection for camera ingest (#2592)

### 📚 Documentation

- Update product-context.md from recent changelogs (#2588)

### ⚙️ Miscellaneous Tasks

- Release 0.5.80 (#2595)

## [0.5.79] - 2026-06-22

### 🚀 Features

- *(airway)* Manual date-window backfill endpoint (Toast/QuickBooks) + bump airway 0.1.10 (#2576)

### 🐛 Bug Fixes

- Web-app load semantic view/topic preview from active IDE branch (#2585)

### ⚙️ Miscellaneous Tasks

- Bump airway to 0.1.12 (#2579)
- Add timeout-minutes guardrails to all workflow jobs (#2586)
- *(airway)* Toast orders → replacing + end-of-load compaction (#2584)
- Release 0.5.79 (#2577)

## [0.5.78] - 2026-06-19

### 🚀 Features

- *(app)* Add world-model LLM proxy endpoint for the voice assistant (#2553)
- *(serve)* Compile-complete stateless serving + ephemeral-env foundations (plan-2) (#2557)
- Show Airhouse server version in settings (#2574)

### 🐛 Bug Fixes

- Unified secrets table (#2556)

### 📚 Documentation

- Fix broken internal links (404s) in /guide pages (#2568)

### ⚙️ Miscellaneous Tasks

- Remove emojis from edge UI copy (#2561)
- Release 0.5.78 (#2571)

## [0.5.77] - 2026-06-18

### 🚀 Features

- Apps-first shell — HQ home, icon rail, global Ask drawer (#2497)

### 💼 Other

- *(deps)* Bump lewagon/wait-on-check-action from 1.7.0 to 1.8.0 (#2558)
- *(deps)* Bump the prod-npm-minor-dependencies group across 2 directories with 27 updates (#2559)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 9 updates (#2560)

### 📚 Documentation

- Remove SQLite to PostgreSQL migration guide (#2563)
- Update Oxygen product description to OS positioning (#2565)
- Finish OS positioning cleanup (changelog + agent context) (#2566)
- Correct inaccurate API/CLI claims and add positioning guardrails (#2567)

### ⚙️ Miscellaneous Tasks

- Release 0.5.77 (#2562)

## [0.5.76] - 2026-06-17

### 🐛 Bug Fixes

- *(airway)* Align overpass test to airway's {bbox} placeholder (#2552)
- Custom-app auth — clear cookie on logout + honor return_to after OAuth (#2555)

### ⚙️ Miscellaneous Tasks

- Release 0.5.76 (#2554)

## [0.5.75] - 2026-06-16

### 🚀 Features

- *(compile)* Compile boundary end-to-end + routing guardrail (re-open of #2494 after revert) (#2505)
- Publish all app definitions (#2510)
- Add pagination and filtering to admin explorer (#2511)
- *(compile)* Compile-boundary production-safety harness (#2524)
- *(admin)* Compile console — aggregate by workspace, full IDs, batch ops + oxy api typed fields (#2525)
- *(serve)* Self-route IdeOnly requests to the ide pod (kill the external route table) (#2526)
- *(ci)* Create composite action for building oxy CLI with multi-target support

### 🐛 Bug Fixes

- *(compile)* Wire db into the global-driver project context (#2514)
- *(admin)* Drop trailing slash on admin/compiles list URL (#2516)
- *(compile)* Make the stateless serve fleet safe (no FS fallthrough) (#2520)
- *(vscode)* Change default formatter for JSONC files to Prettier
- Resolve airway rest_api auth secrets from the secret manager (#2527)
- *(serve)* Classify node-local-state routes IdeOnly for self-routing (#2528)
- /apps/source 404 on serve fleet + onboarding redirect on 'Start asking questions' (#2531)
- *(serve)* S3-mirrored DuckDB fails on the fleet (agent runs: 'no databases configured') (#2533)
- *(compile)* Key idempotent revision reuse on compiler + schema version (#2534)
- *(serve)* Classify all /modeling routes IdeOnly (GET + bare root) (#2536)
- *(agentic)* Resolve relative dates in a configured timezone, not UTC (#2539)
- *(serve)* Make agentic analytics runs work on the stateless serve fleet (#2543)
- *(serve)* List procedures from the compile boundary on the stateless fleet (#2544)
- *(airway)* Use the ***bbox*** placeholder in the overpass source test (#2545)
- *(serve)* Pin the agentic run/exec surface to the ide (tier 1) (#2547)
- *(serve)* Use the local DuckDB connector on FS-backed nodes (ide/all) (#2548)
- *(serve)* Route data-app run to the ide instance (#2549)
- *(serve)* Pin data-app load + result execution to the ide (#2550)

### 📚 Documentation

- Refocus product-context.md as a lean clarifier, not a catalog (#2529)
- Update product-context.md from recent changelogs (#2530)
- Restructure documentation for Oxygen Cloud platform (#2535)
- Use oxygen-hq.com domain and /guide deploy path (#2540)

### 🧪 Testing

- *(serve)* Router-derived completeness gate for workspace route classification (#2537)

### ⚙️ Miscellaneous Tasks

- Unify nextest profile and disable incremental compilation (#2515)
- Bump airway to 0.1.7 (#2517)
- Release 0.5.75 (#2509)

## [0.5.74] - 2026-06-12

### 💼 Other

- *(deps)* Bump the prod-npm-minor-dependencies group across 2 directories with 35 updates (#2501)

### ⚙️ Miscellaneous Tasks

- Release 0.5.74 (#2508)

## [0.5.73] - 2026-06-11

### 🚀 Features

- *(external-api)* Expose anomaly endpoints on external API surface (#2489)
- *(airhouse)* Re-mint pipeline credentials on reconnect via CredentialProvider (#2496)
- *(site-scout)* Procedure-run wiring + airway pin chain + env vars in airway YAMLs (#2433)
- *(compile)* Compile boundary end-to-end — multi-instance ready (#2494)
- *(admin)* Cockpit revamp — internal jobs, custom apps, LLM cost dashboard, cross-tenant explorer (#2503)

### 🐛 Bug Fixes

- *(observability)* Add tcp keepalive to airhouse pgwire connection (#2490)
- *(edge)* Make MediaMTX camera publisher self-heal on stalled feeds (#2493)
- *(edge)* Use RTSP -timeout instead of -rw_timeout for publisher ffmpeg (#2495)

### 💼 Other

- *(deps)* Bump actions/checkout from 4 to 6 (#2500)
- *(deps)* Bump docker/metadata-action from 5 to 6 (#2499)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 7 updates (#2502)

### ⚙️ Miscellaneous Tasks

- Release 0.5.73 (#2492)

## [0.5.72] - 2026-06-10

### ⚙️ Miscellaneous Tasks

- Release 0.5.72 (#2488)

## [0.5.71] - 2026-06-09

### 🐛 Bug Fixes

- *(preagg)* Restore fallback config in serve workspace builder (#2407 regression, fixes 0.5.70 crash-loop) (#2484)

### ⚙️ Miscellaneous Tasks

- Release 0.5.71 (#2485)

## [0.5.70] - 2026-06-09

### 🚀 Features

- Metric tree integration — semantic layer tab, anomaly monitoring, and metric-tree agent tools (#2407)

### 🐛 Bug Fixes

- Customer-apps subdomain login redirect loops to 414 in incognito (#2482)

### ⚙️ Miscellaneous Tasks

- Release 0.5.70 (#2483)

## [0.5.69] - 2026-06-09

### 🚀 Features

- *(edge)* Tailscale funnel + JWT-only auth + UX polish (#2469)
- *(airway)* ClickHouse timeout, settings + batch_size config (airway 0.1.3) (#2479)

### 🐛 Bug Fixes

- *(admin)* Surface subdomain URL for S3 apps too, not just v0 (#2476)
- *(router)* Honor OXY_DATABASE_SSL_MODE in the LISTEN connector (fix chronic router.reconnect TLS handshake flap) (#2480)

### 🚜 Refactor

- Extract credential forms into separate components (#2473)

### ⚙️ Miscellaneous Tasks

- Bump airway to 0.1.3 (#2481)
- Release 0.5.69 (#2477)

## [0.5.68] - 2026-06-08

### 🐛 Bug Fixes

- Enforce active status and expiration checks on API key validation (#2471)
- *(logging)* Suppress raw SQL and TLS chatter under OXY_DEBUG (#2475)

### 📚 Documentation

- Update product-context.md from recent changelogs (#2474)

### ⚙️ Miscellaneous Tasks

- Release 0.5.68 (#2472)

## [0.5.67] - 2026-06-08

### 🚀 Features

- *(custom-apps)* Usage tracking — view events, custom events, Activity tab (#2465)

### 🐛 Bug Fixes

- Host dispatch double-prefixes S3-source app asset URLs → blank page (#2466)
- *(sdk)* Export useTrackEvent + bump @oxy-hq/sdk to 2.1.0 (#2468)

### ⚙️ Miscellaneous Tasks

- Run cargo fmt
- Release 0.5.67 (#2467)

## [0.5.66] - 2026-06-08

### 🚀 Features

- Add workspace path resolution for procedure SQL files (#2456)
- *(admin)* Custom-apps URL chips, /admin landing, version badge, rename (#2463)

### ⚙️ Miscellaneous Tasks

- Release 0.5.66 (#2458)

## [0.5.65] - 2026-06-05

### 🚀 Features

- Add AWS RDS IAM authentication support to worker (#2455)

### ⚙️ Miscellaneous Tasks

- Release 0.5.65 (#2457)

## [0.5.64] - 2026-06-05

### 🚀 Features

- Live operator console for internal jobs admin (#2450)
- *(customer-apps)* Publish org-id, multi-env login, delete cleans S3, new-vs-version (#2452)
- *(edge)* UniFi scan + install/auth diagnostics (#2448)

### 📚 Documentation

- Enhance API documentation with authentication and CLI guides (#2425)

### ⚙️ Miscellaneous Tasks

- Bump airway to 0.1.1 (#2453)
- Restrict edge image build to main repository (#2454)
- Release 0.5.64 (#2451)

## [0.5.63] - 2026-06-04

### 🚀 Features

- Clickhouse source for airway ELT pipeline (#2422)
- QuickBooks Online ELT source + OAuth Connect (#2432)
- Subdomain dispatch (zero-config) + dual-url admin UI for v0 customer apps (#2442)
- Standalone worker fleet + internal jobs admin (#2409)

### 🐛 Bug Fixes

- Silence spurious manifest error for v0 customer apps (#2441)
- Surface real connector error on customer-app query 500s (#2447)

### 💼 Other

- *(deps)* Bump crate-ci/typos from 1.46.3 to 1.47.2 (#2444)
- *(deps)* Bump docker/setup-qemu-action from 3 to 4 (#2443)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 10 updates (#2445)
- *(deps-dev)* Bump the dev-npm-major-dependencies group across 2 directories with 4 updates (#2446)

### ⚙️ Miscellaneous Tasks

- Release 0.5.63 (#2440)

## [0.5.62] - 2026-06-03

### 🐛 Bug Fixes

- Skip worktree copies when discovering semantic files (#2437)

### ⚙️ Miscellaneous Tasks

- Release 0.5.62 (#2438)

## [0.5.61] - 2026-06-03

### 🐛 Bug Fixes

- Load config from worktree subdirectory on branch switch (#2434)
- Get competitor (#2436)

### ⚙️ Miscellaneous Tasks

- Release 0.5.61 (#2435)

## [0.5.60] - 2026-06-03

### 🚀 Features

- Customer-apps platform v2 + v0-flow alignment + cross-subdomain SSO (#2312)
- *(api)* Auto-allow self-origin in the customer-apps gate
- Weather data-enrichment POC (airway weather source + semantic layer) (#2406)
- *(customer-apps)* Reverse-proxy backend for remote-hosted bundles (#2428)
- World model (#2387)

### 🐛 Bug Fixes

- *(api)* Admin app URL is relative; drop OXY_CUSTOMER_APPS_BASE_URL
- *(web)* ResolveBundleUrl explicitly clears a stray port
- *(web)* Default channel to draft for unpublished customer apps

### 🚜 Refactor

- Simplify conditionals and remove unused imports across multiple files
- *(api)* Streamline CORS handling and improve origin checks

### 📚 Documentation

- Update product-context.md from recent changelogs (#2424)

### ⚡ Performance

- Optimize missingSlots computation with caching and bucketing (#2421)
- Batch event queries in run tree endpoint (#2420)

### ⚙️ Miscellaneous Tasks

- Add authentication for private cargo dependencies in weekly autofix workflow
- Monthly dead code cleanup 2026-06-01 (#2418)
- Publish @oxy-hq SDK packages to GitHub Packages (#2427)
- *(sdk)* Publish @oxy-hq SDK to public npm + fix package exports (#2429)
- Update domain from oxy.tech to oxygen-hq.com (#2405)
- *(sdk)* Make SDK publish workflow publish-only (PR-protected main) (#2430)
- Release 0.5.60 (#2419)

## [0.5.59] - 2026-05-29

### 🐛 Bug Fixes

- Stabilize agentic browser test suite on main (#2379)
- Add module type to DuckDB worker initialization (#2404)

### ⚙️ Miscellaneous Tasks

- Simplify git-cliff release notes generation (#2401)
- Release 0.5.59 (#2402)

## [0.5.58] - 2026-05-28

### 🚀 Features

- Cron scheduler — Phase 1 consumer + Phase 2 (backend + UI) (#2350)
- Airlayer build & pull integration for pre-aggregation support (#2334)
- Coordinator dashboard redesign + workspace-scoped metrics (#2380)
- Support git repositories with workspaces in subdirectories (#2400)

### 🐛 Bug Fixes

- Add missing example view (#2373)
- Pass workspace_id to insert_run in preagg worker (#2375)
- Handle chrono::Duration overflow in preagg Every interval (#2395)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 15 updates (#2392)
- *(deps)* Bump crate-ci/typos from 1.46.2 to 1.46.3 (#2390)
- *(deps)* Bump the prod-npm-minor-dependencies group across 2 directories with 15 updates (#2393)

### 🚜 Refactor

- Remove agentic workflows routing agents (#2346)
- Extract error handling logic in airwayReducer (#2398)
- Consolidate tool event emission and file mutation handling (#2399)
- Replace expect_sql() with safer sql() method in analytics (#2396)

### 📚 Documentation

- Revise welcome documentation for Oxygen OS
- Update product-context.md from recent changelogs (#2386)

### ⚙️ Miscellaneous Tasks

- *(skills)* Reconcile knowledge cards with skills@445c5459 (#2374)
- *(skills)* Reconcile knowledge cards with skills@6aa77a42 (#2376)
- *(skills)* Reconcile knowledge cards with skills@95c64756 (#2385)
- *(skills-reconcile)* Allow the oxyhelper bot to trigger reconcile (#2384)
- Restrict agentic browser tests to internal repository (#2394)
- Release 0.5.58 (#2371)

## [0.5.57] - 2026-05-21

### 🐛 Bug Fixes

- Observability drop CREATE INDEX DDL from airhouse backend (#2368)

### 💼 Other

- *(deps)* Bump crate-ci/typos from 1.46.1 to 1.46.2 (#2362)

### ⚙️ Miscellaneous Tasks

- Release 0.5.57 (#2370)

## [0.5.56] - 2026-05-20

### 🚀 Features

- Platform cleanup - refactor workflow run to use orchestrator  runner (#2300)
- Airway ELT integration + streaming pipeline (#2337)
- Add Airhouse observability backend support (#2340)
- Agentic browser test suite + cloud-mode CI matrix job (#2275)
- Add Airhouse observability backend (#2356)
- Agentic browser test skill (migrated from oxy-hq/skills#11) (#2358)
- Data app publish paradigm (#2313)
- Web-app guard third-party renderers with ErrorBoundary (#2332)

### 🐛 Bug Fixes

- Optimize character search for redaction in redact_secrets function
- Downgrade windows-sys dependency versions for compatibility
- Update CI workflow to conditionally use ARM64 runner and disable certain jobs
- Update CI workflow to use consistent runner for ARM64 jobs
- Add periodic WAL checkpoints to bound DuckDB file growth (#2331)
- Improve semantic layer & events handling for builder  (#2343)
- Add logging for workflow file listing errors in OxyProcedureRunner (#2352)
- Scope onboarding wizard state per deployment in local mode (#2302)
- Ide git actions and monaco theme (#2330)
- Web app hidden bugs (#2333)
- Revert observability to env-var credentials (PR #2356 regression) (#2360)

### 📚 Documentation

- Update product-context.md from recent changelogs (#2344)

### ⚡ Performance

- Avoid cloning task_ids in coordinator hot path (#2353)
- Batch query run events to eliminate N+1 queries (#2354)

### ⚙️ Miscellaneous Tasks

- Remove dead code and unused dependencies in web-app (#2324)
- Remove unused Rust dependencies across 10 crates (#2326)
- Conditionally run disk space cleanup on GitHub-hosted runners
- *(skills-reconcile)* Trigger on repository_dispatch from skills (#2328)
- Weekly auto-fix 2026-05-17 (#2339)
- *(skills)* Reconcile knowledge cards with skills@f9ebd8af (#2345)
- Add GitHub App token auth for private cargo dependencies (#2351)
- Remove base parameter from paths-filter
- Update BUILD_DOCKER condition in public-release.yaml
- Use short SHA instead of date for edge image tags (#2357)
- Release 0.5.56 (#2325)

## [0.5.55] - 2026-05-14

### 🚀 Features

- Add airhouse local dev compose stack (#2301)
- Update dependencies and improve component configurations
- Add additional commands to permissions in settings.json

### 💼 Other

- *(deps)* Bump crate-ci/typos from 1.45.2 to 1.46.1 (#2315)
- *(deps-dev)* Bump the dev-npm-major-dependencies group across 1 directory with 2 updates (#2320)
- *(deps)* Bump the prod-cargo-minor-dependencies group across 1 directory with 5 updates (#2322)

### ⚙️ Miscellaneous Tasks

- Update dependencies in sdk/typescript and web-app
- Simplify public release workflow and speed up builds (#2294)
- Release 0.5.55 (#2314)

## [0.5.54] - 2026-05-12

### 🚀 Features

- Web-app mobile usability and fix bugs (#2299)

### 🐛 Bug Fixes

- Web-app billing settings loading state (#2296)
- Surface billing feature flag in admin UI (#2295)

### 📚 Documentation

- Update product-context.md from recent changelogs (#2307)
- Update DEVELOPMENT.md to clarify HTTPS setup for local development and remove outdated sections
- Update DEVELOPMENT.md

### ⚙️ Miscellaneous Tasks

- Clean up formatting and comments in Claude Code Review workflow
- Update CI workflows and configurations, remove demo README and Fly configuration
- Update README, bump turbo version in package.json and pnpm-lock.yaml, and fix turbo schema URL
- Release 0.5.54 (#2306)

## [0.5.53] - 2026-05-11

### 🚀 Features

- Airhouse sa integration (#2274)
- Integrate Oxygen design system token layer (#2157)
- *(builder)* On-demand reference cards + onboarding quality + perf (#2234)
- Enhance comment formatting rules for Claude Code Review

### ⚙️ Miscellaneous Tasks

- Remove daily edge build schedule and adjust concurrency settings in public release workflow
- Weekly auto-fix 2026-05-10 (#2304)
- Update workspace exclude list to improve bundle size
- Release 0.5.53 (#2293)

## [0.5.52] - 2026-05-07

### 🚀 Features

- Airhouse onboarding (#2219)
- Billing allow tiered prices in provisioning (#2263)
- Enhance version bump script to read workspace member versions from Cargo.toml
- Update content changelog workflow to handle existing drafts and streamline PR creation
- Unified settings dialog (#2270)

### 🐛 Bug Fixes

- Web-app redirect immediately when deleting current workspace (#2271)

### 💼 Other

- *(deps)* Bump slackapi/slack-github-action from 3.0.2 to 3.0.3 (#2277)
- *(deps)* Bump fpicalausa/remove-stale-branches from 2.4.0 to 2.6.1 (#2276)
- *(deps-dev)* Bump lint-staged from 16.4.0 to 17.0.2 in the dev-npm-major-dependencies group across 1 directory (#2283)
- *(deps)* Bump the prod-npm-minor-dependencies group across 2 directories with 11 updates (#2279)

### ⚙️ Miscellaneous Tasks

- Update dependencies in TypeScript SDK and web app
- Release 0.5.52 (#2272)

## [0.5.51] - 2026-05-06

### 🚀 Features

- New demo_project, split demo_project into simple init template + internal_demo showcase (#2264)
- Admin endpoint to resync org billing from Stripe (#2258)
- Builder fixes and improvements (#2259)

### 🐛 Bug Fixes

- Update checkout step to use sparse checkout for Dockerfile

### ⚙️ Miscellaneous Tasks

- Update README banner (#2269)
- Release 0.5.51 (#2266)

## [0.5.50] - 2026-05-05

### 🚀 Features

- Add script to mirror 'oxy' container packages to 'oxygen' aliases
- Stripe integration (#2166)
- Improve mention (#2200)

### 🐛 Bug Fixes

- Retry transient OpenAI errors on OSS path and connection failures (#2260)
- Remove confusing "Local mode" banner (#2261)
- Web-app onboarding picker icon overflow + App2 dashboard not surfaced (#2262)

### ⚙️ Miscellaneous Tasks

- Update references from 'oxy' to 'oxygen' in workflows and scripts
- Update references from 'oxy-nightly' to 'oxygen-nightly' in public release workflow
- Release 0.5.50 (#2257)

## [0.5.49] - 2026-05-04

### ⚙️ Miscellaneous Tasks

- Update 'oxy' to 'oxygen' (#2255)
- Update repository references from 'oxy' to 'oxygen' in workflow files
- Filter Slack block types to prevent injection attacks (#2245)
- Release 0.5.49 (#2256)
- Update repository references from 'oxy' to 'oxygen' in public release workflow

## [0.5.48] - 2026-05-04

### 🚀 Features

- Use blockit to render sql aritfact (#2216)
- Implement verfied queries (#2229)

### 🐛 Bug Fixes

- Web-app reset AppPreview state when switching between apps (#2227)

### 🚜 Refactor

- Replace println! and styled text with structured tracing logs (#2226)
- DuckDB init_ducklake to use spawn_blocking (#2248)

### ⚡ Performance

- Optimize workflow state writes with incremental result deltas (#2228)

### 🧪 Testing

- Add unit tests for RetryContext advance methods (#2247)
- Add concurrent init race condition test for DuckDBPool (#2252)

### ⚙️ Miscellaneous Tasks

- Prevent CI jobs from running on release chore commits
- Weekly auto-fix 2026-05-03 (#2238)
- Add logging for DuckDB pool file-stat failures (#2243)
- Replace debug_assert with error handling for decider result validation (#2241)
- Refactor SQL placeholder generation into reusable helper (#2242)
- Escape SQL strings in DuckDB configuration (#2244)
- Add tests for Anthropic tool message conversion (#2246)
- Release 0.5.48 (#2224)

## [0.5.47] - 2026-05-01

### 🐛 Bug Fixes

- Home page false LLM key warning when secret is in env vars (#2218)

### ⚙️ Miscellaneous Tasks

- Release 0.5.47 (#2222)

## [0.5.46] - 2026-04-30

### 🚀 Features

- *(slack)* Add staging manifest for Oxygen Slack app
- Airform integration (#2089)

### 🐛 Bug Fixes

- Better handling for rate limit and tool error (#2207)

### 💼 Other

- *(deps)* Bump crate-ci/typos from 1.45.1 to 1.45.2 (#2214)
- *(deps)* Bump slackapi/slack-github-action from 3.0.1 to 3.0.2 (#2213)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 6 updates (#2215)

### 🚜 Refactor

- Workspace manager and remove chart image storage (s3) (#2217)

### 📚 Documentation

- Airform docs (#2211)

### ⚙️ Miscellaneous Tasks

- Release 0.5.46 (#2209)

## [0.5.45] - 2026-04-29

### 🚀 Features

- Universal slack bot with multiple tenants support (#2134)
- *(s3)* Default to presigned URLs; drop ACL escape hatch (#2201)

### 🐛 Bug Fixes

- Remove unused import of EntityTrait in Slack tests
- Add back some old migrations instead of removing them
- *(slack)* Wire headless chart renderer so S3 env vars actually take effect
- *(slack)* Bot goes silent when chart-publisher init fails (#2205)
- Unify workspace onboarding for demo / github / blank (#2202)

### ⚙️ Miscellaneous Tasks

- Release 0.5.45 (#2199)

## [0.5.44] - 2026-04-28

### ⚙️ Miscellaneous Tasks

- Rebrand "Oxy" to "Oxygen" across codebase (#2194)
- Release 0.5.44 (#2198)

## [0.5.43] - 2026-04-28

### 🐛 Bug Fixes

- Issues with org switching / onboarding state leakage (#2188)
- Scope secret update/delete to project_id (#2192)

### ⚙️ Miscellaneous Tasks

- Release 0.5.43 (#2193)

## [0.5.42] - 2026-04-28

### 🐛 Bug Fixes

- Azure openai not working with new agentic workflow (#2189)

### ⚙️ Miscellaneous Tasks

- Release 0.5.42 (#2190)

## [0.5.41] - 2026-04-27

### 🐛 Bug Fixes

- Replace arduino/setup-protoc with apt for Protoc installation to avoid GitHub rate limits

### ⚙️ Miscellaneous Tasks

- Release 0.5.41 (#2187)

## [0.5.40] - 2026-04-27

### 🐛 Bug Fixes

- Update schema reference in consistency procedure YAML

### 💼 Other

- *(deps)* Upgrade arrow/parquet/duckdb to 58, sqlparser to 0.61 (#2159)

### 🚜 Refactor

- Web-app drop oxy gif from home page and tidy layout

### ⚙️ Miscellaneous Tasks

- Remove outdated arrow dependency version from Cargo.lock
- Release 0.5.40 (#2185)

## [0.5.39] - 2026-04-27

### 🚀 Features

- Polish agentic onboarding - live app titles, one-shot route (#2168)
- Airhouse integration (#2131)
- *(agentic-llm)* Enable Anthropic prompt caching for analytics + builder (#2172)
- Improve DuckDB onboarding upload UX (#2180)
- Validate LLM API key early in onboarding (blank + GitHub flows) (#2182)

### 🐛 Bug Fixes

- Adjust airlayer::View struct to new types (#2173)
- *(clickhouse)* Semantic query stats, host URL handling, and onboarding form (#2175)
- Harden agentic onboarding — drop unsupported warehouses, BigQuery key textarea, DuckDB stats resilience (#2178)
- Scope workspace name uniqueness per organization (#2183)

### 💼 Other

- Bump airlayer to latest main (b8c734d) (#2170)
- *(deps)* Bump the prod-npm-minor-dependencies group across 2 directories with 7 updates (#2155)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 2 directories with 2 updates (#2141)

### 🚜 Refactor

- Remove semantics.yml and oxy_globals (#2171)

### 📚 Documentation

- Update product-context.md from recent changelogs (#2184)

### ⚙️ Miscellaneous Tasks

- Update changelog action token handling
- Weekly auto-fix 2026-04-26 (#2177)
- Update .trivyignore comments for clarity and add missing file path
- Update json schemas
- Update GitHub App token configuration to use client-id instead of app-id
- Release 0.5.39 (#2167)

## [0.5.38] - 2026-04-24

### 🚀 Features

- Support authentication with rds using aws iam role auth (#2135)
- Agentic onboarding (#1850)

### 🐛 Bug Fixes

- Permission bugs (#2146)

### 💼 Other

- Add Trivy security scanning to CI/CD pipeline (#2156)

### ⚙️ Miscellaneous Tasks

- Fix multiple ci issues
- Add CSS and JS file types to workflow paths (#2160)
- Release 0.5.38 (#2145)

## [0.5.37] - 2026-04-23

### 🚀 Features

- Add direct pull functionality to IDE header when on main  (#2096)
- Duckdb/postgres/clickhouse  observability backend (#2094)
- Support multi tenancy (#2040)
- Apply facade to agentic crates (#2034)
- Multi org improvement (#2120)

### 🐛 Bug Fixes

- Add id-token write permission and remove invalid input in content-changelog workflow (#2092)
- Update bump-version script to modify Cargo.lock along with Cargo.toml
- Agentic.yml validation, runtime errors, secrets resolution, Snowflake stats (#2102)
- *(web-app)* Chart/answer gap + sidebar icon alignment (#2108)
- Add retry logic for transient PostgreSQL connection errors (#2109)
- Hotfix for backend selection observability and add docs (#2113)
- Update dependencies rand for security issue
- *(duckdb)* Validate path, filter extensions, handle collisions (#2122)
- *(server)* Install PlatformContext and BuilderBridges in local mode (#2130)
- Agentic state init (#2133)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 8 updates (#2116)
- *(deps)* Bump astral-sh/setup-uv from 5 to 7 (#2115)
- *(deps)* Bump lewagon/wait-on-check-action from 1.6.1 to 1.7.0 (#2114)
- *(deps)* Bump the prod-cargo-minor-dependencies group across 1 directory with 9 updates (#2118)
- *(deps)* Bump the prod-cargo-major-dependencies group across 1 directory with 17 updates (#2121)
- Upgrade rust toolchains
- Bump arrow to 57, upgrade lancedb/duckdb/snowflake-api (#2129)
- *(deps)* Bump actions/github-script from 8 to 9 (#2125)
- *(deps)* Bump peter-evans/create-pull-request from 7 to 8 (#2124)
- *(deps)* Bump rustls from 0.23.38 to 0.23.39 in the prod-cargo-minor-dependencies group across 1 directory (#2138)

### 🚜 Refactor

- *(docs)* Update backend architecture link and add new documentation file

### 📚 Documentation

- Update product-context.md from recent changelogs (#2110)

### ⚙️ Miscellaneous Tasks

- Update changelog workflow to support manual PR resolution and refine version input description
- Auto update product context (#2099)
- Weekly auto-fix 2026-04-19 (#2106)
- Format CI workflow and remove clickhouse dependency
- Upgrade react-syntax-highlighter to v16 and fix refractor imports (#2123)
- Update pnpm and action-gh-release versions in CI workflows
- Enhance Slack notification conditions for stable releases and changelog updates
- Add verification for edge Docker image publication in Slack announcements
- Update npm package ecosystem to include web-app directory for dependency updates
- Downgrade windows-sys and socket2 dependencies in Cargo.lock
- Update cargo deps
- Update dependencies in package.json
- Downgrade pnpm action version to v5
- Release 0.5.37 (#2093)

## [0.5.36] - 2026-04-16

### 🚀 Features

- Builder agent improvements (#2078)
- Add time awareness to analytics agent (#2082)
- Allow save on main for local proj and deploy to separate branch (#2087)
- Add verified badge on analytic agent (#2081)

### 🐛 Bug Fixes

- Handle batched tool_use blocks when resuming from suspension (#2054)
- Shutdown signal handling (#2066)
- Markdown directives swallow colons in text (e.g. timestamps) (#2083)
- Task-level replay button now triggers workflow execution from selected step (#2077)
- Resolve duplicate error display and add dismiss button in SQL editor (#1809)

### 💼 Other

- *(deps)* Bump actions/upload-artifact from 4 to 7 (#2067)
- *(deps)* Bump the prod-npm-minor-dependencies group with 11 updates (#2069)
- *(deps)* Bump crate-ci/typos from 1.44.0 to 1.45.1 (#2068)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 1 directory with 8 updates (#2071)
- *(deps)* Upgrade vite from 7.3.1 to 8.0.8 in package.json and pnpm-lock.yaml
- *(ci)* Simplify public announce workflow and enhance changelog generation
- *(deps-dev)* Bump typescript from 5.9.3 to 6.0.2 in the dev-npm-major-dependencies group across 1 directory (#2080)

### 🚜 Refactor

- Simplify conditionals in extract_all_propose_changes and validation functions

### 📚 Documentation

- Delete internal-docs/local-git-branching.md

### ⚙️ Miscellaneous Tasks

- Update prepare-release workflow to install uv and enhance changelog generation script
- Refactor changelog generation workflow and update dependencies to version 0.5.35
- Upgrade airlayer to v0.0.9 (#2053)
- Use git-cliff --latest for GitHub Release notes on public repo
- Unify all deps and optimize ci (#2063)
- Remove automated label from weekly enhancement issue creation
- Update version bump rules for pre-1.0 and post-1.0 handling
- Release 0.5.36 (#2062)

## [0.5.35] - 2026-04-10

### 🐛 Bug Fixes

- Use produced key for hotkeys to support all keyboard layouts (#2056)

### ⚙️ Miscellaneous Tasks

- Update release scripts to use uv and add content changelog generation
- Enhance changelog generation with local dry-run tool and improved context fetching
- Update conditions for changesets and claude-review jobs to exclude release branches
- Release 0.5.35 (#2061)

## [0.5.34] - 2026-04-10

### 🐛 Bug Fixes

- Builder agent config variants (#2043)

### 💼 Other

- Switch to release-plz from google release please (#2057)

### ⚙️ Miscellaneous Tasks

- Refactor release process and remove release-plz configuration
- Release 0.5.34 (#2058)
- Release 0.5.34 (#2059)
- Extract version from commit message using regex pattern
- Release 0.5.34 (#2060)

## [0.5.33] - 2026-04-09

### 🚀 Features

- Thinking budget toggle (#1847)
- New builder agent (#1815)
- Workspace management and onboarding process (#1821)
- Handle multi installations and multi accounts
- Add GitHub access token handling for user authentication and installation management

### 🐛 Bug Fixes

- Ui ux semantic inconsistent (#1770)
- Builder bugs (#2036)
- Context graph UI (#2037)
- Enhance branch naming and UI adjustments in BranchQuickSwitcher
- Enhance base URL extraction for GitHub OAuth flow
- Improve GitHub OAuth flow and installation handling
- Implement selection token for GitHub OAuth installation picking flow
- Github multi account installation
- Upgrade major versions for frontend packages (#1839)
- Bring back DuckDB initialization logic and state management
- Update dependency consolidation steps to avoid running cargo commands
- Add critical note on handling default features for workspace dependencies
- Update dependencies to latest versions for improved stability and performance

### 💼 Other

- *(deps)* Bump actions/create-github-app-token from 2 to 3 (#2031)
- *(deps)* Bump lewagon/wait-on-check-action from 1.5.0 to 1.6.1 (#2030)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 1 directory with 10 updates (#2035)

### 🚜 Refactor

- Scan entire project for semantic layer files (#1843)
- Initialization guards, tool descriptions, and error handling (#1853)

### 📚 Documentation

- Update workspace layout in CLAUDE.md and workflow file for clarity and completeness
- Add docs for the new cloud mode and local mode
- Update GitHub App setup documentation for clarity and accuracy
- Add docs for the new cloud mode and local mode (#2042)

### ⚙️ Miscellaneous Tasks

- Upgrade airlayer to latest commit (#1848)
- Add weekly enhancements workflow for Claude
- Add missing GITHUB_TOKEN environment variable in workflow
- Add weekly auto-fix workflow for Rust and frontend formatting
- Remove version specification for pnpm installation
- Enhance weekly auto-fix workflow with Rust toolchain and pnpm cache setup
- Update weekly auto-fix workflow to use GitHub App token for authentication
- Enhance weekly auto-fix workflow with dynamic date in commit message and PR title
- Update autofix workflow
- Update weekly autofix workflow configuration
- Weekly auto-fix 2026-04-08 (#2041)
- Weekly auto-fix 2026-04-09 (#2046)
- Add transform configuration for handling import.meta in TypeScript SDK
- Update dependencies in package.json for sdk/typescript and web-app
- Update dependencies across multiple crates to latest versions
- Narrow down duckdb version
- Enhance weekly workflows with dependency consolidation and analysis steps
- Enable full output for Claude code review and weekly enhancements workflows
- Disable full output for Claude code review in workflows
- *(main)* Release (#1845)

## [0.5.32] - 2026-04-02

### 🚀 Features

- New fsm agentic workflow (#1781)

### 🐛 Bug Fixes

- Issue with testing progress bar (#1827)
- Biome format (#1840)

### 💼 Other

- *(deps)* Bump slackapi/slack-github-action from 2.1.1 to 3.0.1 (#1829)

### ⚙️ Miscellaneous Tasks

- Unify rust version, update rust and format codes
- Add version to agentic core
- *(main)* Release (#1817)

## [0.5.31] - 2026-03-26

### 🚜 Refactor

- Update control type in TimeDimensionsField to WorkflowFormData and improve type safety

### ⚙️ Miscellaneous Tasks

- Release 0.5.31
- *(main)* Release (#1814)

## [0.5.30] - 2026-03-26

### 🚀 Features

- Replace CubeJS with o3 for in-process semantic SQL compilation (#1794)
- Add secrets management feature with environment variable support (#1795)
- Detect secrets from ENV (#1812)
- Git workflow for IDE (#1790)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-major-dependencies group across 1 directory with 2 updates (#1803)

### 🚜 Refactor

- Remove rollup-plugin-esbuild and update visualizer configuration
- Simplify conditional statements for clarity in multiple files
- Remove Cube.js semantic engine and update related documentation (#1810)

### ⚙️ Miscellaneous Tasks

- Upgrade depes
- Add peer dependency rules for TypeScript ESLint packages in package.json
- *(main)* Release (#1808)

## [0.5.29] - 2026-03-24

### 🐛 Bug Fixes

- Chart rendering race condition
- Chart rendering race condition (#1800)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 1 directory with 13 updates (#1805)
- *(deps)* Bump dorny/paths-filter from 3 to 4 (#1802)
- *(deps)* Bump pnpm/action-setup from 4 to 5 (#1801)

### ⚙️ Miscellaneous Tasks

- Release 0.5.29
- *(main)* Release (#1798)

## [0.5.28] - 2026-03-23

### 🚀 Features

- Add Makefile for project setup, build, and development tasks
- Support Looker Explore in Dev Portal semantic layer (#1730)
- Remove database dependency for oxy run cli command  (#1778)
- New testing UI (#1727)
- Add GitHub Copilot code review instructions
- Allow for individual test case runs via cli (#1792)
- Add lovable integration instructions and starter prompt to our public docs (#1760)

### 🐛 Bug Fixes

- Change log level to debug for checkpoint not found error (#1749)

### 💼 Other

- *(deps-dev)* Bump tsdown from 0.20.3 to 0.21.2 in the dev-npm-minor-dependencies group across 1 directory (#1767)
- *(deps)* Bump docker/build-push-action from 6 to 7 (#1786)
- *(deps)* Bump docker/setup-buildx-action from 3 to 4 (#1785)

### 📚 Documentation

- Add product context to claude (#1784)
- Update welcome documentation for clarity and precision

### ⚙️ Miscellaneous Tasks

- Format codes
- Update dependency to resolve dependabot issue
- *(main)* Release (#1779)

## [0.5.27] - 2026-03-12

### 🐛 Bug Fixes

- Db connections not reused (#1763)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1776)

## [0.5.26] - 2026-03-12

### 🚀 Features

- Enhance DateControl with calendar popover and input synchronization
- Replace ontology with context graph (#1771)

### 🐛 Bug Fixes

- Remove unnecessary react-dom/client dependency from Vite config
- Optimize chunking strategy in Vite config for better performance

### 📚 Documentation

- Clarify Oxygen platform description (#1769)

### ⚙️ Miscellaneous Tasks

- Update dependencies in TypeScript SDK and web app
- *(main)* Release (#1764)
- Release 0.5.26
- *(main)* Release (#1772)

## [0.5.25] - 2026-03-11

### 🚀 Features

- Agent testing framework (#1714)
- Improve chart (#1728)
- Add control and row to block editor of apps (#1761)

### 🐛 Bug Fixes

- Always log to file, mirror to stdout when OXY_DEBUG=true (#1759)
- UI ux inconsitant (#1740)
- Skip hidden dirs in agent/workflow file scanning (#1762)

### 💼 Other

- *(deps)* Bump docker/login-action from 3 to 4 (#1752)
- *(deps)* Bump crate-ci/typos from 1.43.5 to 1.44.0 (#1751)

### ⚙️ Miscellaneous Tasks

- Update json schemas
- *(main)* Release (#1756)

## [0.5.24] - 2026-03-09

### 🚀 Features

- Add type to app result task outputs (#1731)

### 🐛 Bug Fixes

- Update email validation logic and configuration for magic link authentication

### 📚 Documentation

- Update deployment docs

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1748)

## [0.5.23] - 2026-03-07

### 🐛 Bug Fixes

- Infinite loop on FE for procedure with loops (#1746)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1747)

## [0.5.22] - 2026-03-06

### 🚀 Features

- Improve looker task form (#1729)

### 🐛 Bug Fixes

- Disable "Automate this" button in readonly mode (#1739)
- Run index duplication (#1743)

### 💼 Other

- *(deps)* Bump the prod-npm-minor-dependencies group across 1 directory with 21 updates (#1741)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1742)

## [0.5.21] - 2026-03-06

### 🚀 Features

- Update permissions in Claude review workflow to include actions read access
- Login by magic link with email (#1713)
- Rename automation to procedure (#1715)
- Add simple invitation flow for magic login (#1717)
- Add API Keys page and integrate into settings layout (#1724)
- Looker integration (#1542)

### 🐛 Bug Fixes

- Add horizontal padding to thread message containers (#1711)
- Remove built-in mode references and clean up authentication logic (#1716)
- Enhance magic link email design and styling
- Add bottom padding to FieldsSelectionPanel for full scroll (#1709)
- Update logo image source in invitation and magic link email templates
- Simplify logo display in invitation and magic link email templates
- Update logo dimensions in invitation and magic link email templates
- Update footer copyright and description in invitation and magic link email templates

### 💼 Other

- *(deps)* Bump actions/upload-artifact from 6 to 7 (#1719)
- *(deps)* Bump actions/download-artifact from 7 to 8 (#1720)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 1 directory with 6 updates (#1725)
- *(deps-dev)* Bump rollup-plugin-visualizer from 6.0.5 to 7.0.0 in the dev-npm-major-dependencies group (#1722)

### 📚 Documentation

- Update welcome doc
- Add WSL 2 setup and troubleshooting for Rancher Desktop on Windows
- Streamline getting-started flow and add prerequisites page

### ⚙️ Miscellaneous Tasks

- Refactor code for improved readability and performance in various modules
- Release 0.5.21
- Comment out free disk space step in CI and coverage workflows
- Remove image from email signin
- *(main)* Release (#1712)

## [0.5.20] - 2026-02-27

### 🚀 Features

- Update async-openai dependency to version 0.33.0 and adjust features across crates
- Refactor automations into routines (#1686)
- Enhance semantic_query output for chaining (#1694)

### 📚 Documentation

- Rename Oxy to Oxygen throughout README

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1704)

## [0.5.19] - 2026-02-26

### 🚀 Features

- Add readonly mode support to server and API endpoints (#1700)
- Enhance anthropic support  (#1701)

### 💼 Other

- *(deps)* Bump crate-ci/typos from 1.43.4 to 1.43.5 (#1678)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 1 directory with 10 updates (#1696)

### 📚 Documentation

- Add readonly mode

### ⚙️ Miscellaneous Tasks

- Add Claude Code Review workflow for automated pull request reviews
- Add missing id-token permission for Claude Code Review workflow
- Enhance Claude Code Review workflow with detailed prompt and tracking
- Update Claude Code Review workflow to trigger on reopened pull requests
- Smoke test not running the right sql
- Gen config schema
- *(main)* Release (#1684)

## [0.5.18] - 2026-02-18

### 🚀 Features

- Rename Local Development Project to Oxygen and Dev Mode to Developer Portal (#1682)
- Cache app result by default (#1675)

### 🐛 Bug Fixes

- Use plural path for apps (#1683)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1677)

## [0.5.17] - 2026-02-15

### 🚀 Features

- Add DOMO_DEVELOPER_TOKEN to CI environment variables
- Add DOMO_DEVELOPER_TOKEN to CI environment variables

### 🐛 Bug Fixes

- Update method name for retrieving charts directory in get_app_result (#1674)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1673)

## [0.5.16] - 2026-02-13

### 🚀 Features

- Add domo support (#1665)
- Add internal API server support with authentication middleware
- Add internal API server support with authentication bypass (#1667)
- Export viz by api - use serverside rendering (#1668)
- Add headless browser support for server-side ECharts rendering … (#1670)
- App api (#1671)

### 🐛 Bug Fixes

- Update coverage report command to specify profile
- Agent problem with time dimensions (#1659)
- Show time dimension in x axis dropdown (#1658)
- Internal port (#1672)
- Add missing dependencies for headless browser support in Dockerfiles
- Update Chromium path in Dockerfiles and remove unused dependencies
- Add another simpler fix for headless chrome

### 💼 Other

- *(deps-dev)* Bump eslint from 9.39.2 to 10.0.0 in the dev-npm-major-dependencies group (#1637)
- Simplify Vite cache path in public release workflow
- Add job to download latest edge binary for Dockerfile-only changes
- Remove caching from release CLI job in public release workflow

### ⚙️ Miscellaneous Tasks

- Update CI configuration with new API keys and change working directory for smoke tests
- Update workflows to include docker outputs in changesets and coverage jobs
- Update permissions for Changesets job in coverage workflow
- *(main)* Release (#1669)

## [0.5.15] - 2026-02-12

### 🚀 Features

- Implement incremental build system for semantic layer (#1652)

### 🐛 Bug Fixes

- Update actions/download-artifact version to v7 in CI and release workflows
- Update health endpoint URLs and enhance smoke tests with additional API checks
- Update coverage workflow and improve dev build performance

### 💼 Other

- *(deps)* Bump the prod-cargo-minor-dependencies group across 1 directory with 7 updates (#1663)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 6 updates (#1634)
- *(deps)* Bump the prod-npm-minor-dependencies group with 6 updates (#1633)
- Fix frontend build issue
- Improve frontend build pipeline

### ⚙️ Miscellaneous Tasks

- Update lint-staged configuration to prevent errors on unmatched files
- Update link text from "Dev Mode" to "Dev Portal" in sidebar and tests
- Update deps
- Update sccache configuration for clarity and maintainability
- *(main)* Release (#1666)

## [0.5.14] - 2026-02-11

### 🐛 Bug Fixes

- Resolve .semantics permission issues on WSL (#1661)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1660)

## [0.5.13] - 2026-02-11

### 🚀 Features

- Add version banner (#1656)

### 🐛 Bug Fixes

- Special characters are causing the frontend to crash (#1654)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1657)

## [0.5.12] - 2026-02-11

### 🐛 Bug Fixes

- Ensure Slack notification is sent only when a channel is specified
- Remove unnecessary package build step in CI workflow
- Otel not save traces (#1653)

### ⚙️ Miscellaneous Tasks

- Update release scripts to improve timestamp handling and concurrency management
- Split coverage workflow to reduce time
- Update Slack notification channel to product-releases-prod
- *(main)* Release (#1655)

## [0.5.11] - 2026-02-10

### 🚀 Features

- Implement incremental build system for semantic layer (#1649)

### 💼 Other

- *(deps)* Bump crate-ci/typos from 1.43.0 to 1.43.4 (#1632)

### ⚙️ Miscellaneous Tasks

- Release 0.5.11
- *(main)* Release (#1650)

## [0.5.10] - 2026-02-10

### 🐛 Bug Fixes

- App runner task output should be accumulate (#1646)

### 🧪 Testing

- Update test command to limit failures and improve coverage reporting

### ⚙️ Miscellaneous Tasks

- Update installation script
- App builder semantic query filter improvements (#1647)
- Update CI workflow to remove max-fail option
- *(main)* Release (#1648)

## [0.5.9] - 2026-02-10

### 🐛 Bug Fixes

- Cannot connection otel (#1645)
- Allow proper injection of task output to agent prompt (#1644)
- Missing default tool name (#1642)

### 📚 Documentation

- Update README and script to reflect changes from nightly to edge builds

### ⚙️ Miscellaneous Tasks

- Update CI workflow
- *(main)* Release (#1643)

## [0.5.8] - 2026-02-10

### 🚀 Features

- Time dimension (#1627)
- Add script to list available Oxy releases with filtering options

### 🐛 Bug Fixes

- Ensure jobs run only on successful dependencies in public release workflow
- Add markdown specifier for table data (#1640)

### 💼 Other

- *(deps)* Bump actions/checkout from 4 to 6 (#1631)

### 🚜 Refactor

- Simplify variable usage and improve readability in CI and auth modules
- Consolidate E2E tests into a single workflow

### ⚙️ Miscellaneous Tasks

- Add json schemas
- Shorten readme
- *(main)* Release (#1641)

## [0.5.7] - 2026-02-09

### 🚀 Features

- Improve sql ide (#1609)
- Add manual refresh database sidebar (#1619)

### 🐛 Bug Fixes

- Use workflow_ref for workflow execution (#1616)
- Remove double routing agent name prefix (#1617)
- App crash when run workflow (#1620)
- Handle unique constraint violation when creating user (#1621)
- Remove tracing logs and improve database management options (#1622)
- Show semantic queries in automation run logs (#1613)
- Sometimes save change does not appear (#1625)
- Enhance enterprise network removal with retry logic (#1626)
- Sometimes save change does not appear (#1628)
- Update PostgreSQL image from 18-alpine to 18.1 across configurations
- Artifact not save (#1630)

### 🧪 Testing

- Add test coverage and enhance unit test (#1598)
- Add smoke test
- Simplify cargo build command in CI workflow

### ⚙️ Miscellaneous Tasks

- Restructure GitHub workflows for improved release management and Docker image publishing
- *(main)* Release (#1618)

## [0.5.6] - 2026-02-05

### 🚀 Features

- *(logging)* Enhance logging configuration for cloud and local environments (#1604)
- Add strict validation for yaml objects (#1603)

### 🐛 Bug Fixes

- Semantic query execution error persist (#1599)
- Enhance semantic container management with volume mount validation (#1602)
- Timezone in query result (#1610)

### 💼 Other

- *(deps-dev)* Bump markdownlint-cli2 from 0.17.2 to 0.20.0 in the dev-npm-minor-dependencies group across 1 directory (#1607)

### 🚜 Refactor

- Use a better linter & formatter for web (#1605)

### 🧪 Testing

- Update typos configuration to include consts and fix formatting

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1597)
- Update dependencies in TypeScript SDK and web app
- Release 0.5.6
- *(main)* Release (#1611)

## [0.5.5] - 2026-02-03

### 🚀 Features

- Optimize docker buildtime (#1582)
- Sql ide (#1556)
- Add execute sql query shortcut (#1591)
- Update workflows for Slack notifications and concurrency management

### 🐛 Bug Fixes

- Result query table state reset (#1590)
- Add paging and sort for sql result table (#1594)

### 💼 Other

- *(deps)* Bump the prod-cargo-minor-dependencies group across 1 directory with 4 updates (#1573)
- Disable provenance in Docker build args
- *(deps)* Bump crate-ci/typos from 1.42.2 to 1.43.0 (#1592)

### ⚙️ Miscellaneous Tasks

- Update deps
- Update tag for edge build
- Upgrade rust version (#1589)
- *(main)* Release (#1588)

## [0.5.4] - 2026-01-30

### 🐛 Bug Fixes

- Update StartArgs to include enterprise flag in ServeArgs

### 🧪 Testing

- Prevent parallel test with build

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1581)

## [0.5.3] - 2026-01-30

### 🐛 Bug Fixes

- Bring back enterprise flag for oxy serve

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1579)

## [0.5.2] - 2026-01-30

### 🚀 Features

- Add better check for better runtime and clarify in docs (#1577)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1578)

## [0.5.1] - 2026-01-29

### 🚜 Refactor

- Simplify output handling and improve readability in various modules

### ⚙️ Miscellaneous Tasks

- Release 0.5.0
- *(main)* Release (#1574)
- Bump version
- Release 0.5.1
- *(main)* Release (#1576)

## [0.4.11] - 2026-01-29

### 🚀 Features

- Move database management and activity logs to the developer portal (#1550)
- Add oxy start enterprise (#1551)
- Add document for observability (#1553)
- Remove sqlite (#1557)
- Add clean option to start command and improve Docker management (#1568)
- Start semantic engine in Oxy Enterprise (#1571)

### 🐛 Bug Fixes

- Observability follow up (#1555)
- Semantic query artifact (#1566)
- Oxy build cannot run (#1572)

### 💼 Other

- *(deps)* Bump lewagon/wait-on-check-action from 1.4.1 to 1.5.0 (#1560)
- *(deps)* Bump crate-ci/typos from 1.42.1 to 1.42.2 (#1559)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 9 updates (#1561)

### 🚜 Refactor

- Reduce number of logs (#1567)

### 📚 Documentation

- Re-add docs folder into oxy internal (#1558)
- Remove some non existent folder
- Oxy start with --clean

### 🧪 Testing

- Handle some edge cases in tests

### ⚙️ Miscellaneous Tasks

- Update release version output to use correct variable format
- Update docs
- Add back apple intel to installation script
- Minor improvements
- *(main)* Release (#1552)

## [0.4.10] - 2026-01-22

### 🚀 Features

- Implement observability metrics (#1521)
- Add file input option for intent testing and improve question retrieval (#1540)
- #1537 make various fields in the GUI dropdowns / search filters (#1543)
- Create an add file button in object view in dev portal (#1541)
- Llm infra slice (#1526)

### 🐛 Bug Fixes

- Allow permissive deserialization of openai completion responses (#1539)
- V0 merge conflicts (#1548)

### 💼 Other

- *(deps)* Bump crate-ci/typos from 1.42.0 to 1.42.1 (#1530)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 2 updates (#1532)
- *(deps-dev)* Bump the dev-npm-major-dependencies group with 5 updates (#1534)

### 🧪 Testing

- Fix end to end tests failure

### ⚙️ Miscellaneous Tasks

- Add missing sqlite to postgres file
- Add mode switcher for topic and view IDE + error handling + code refactoring (#1482)
- Cargo format and fix
- Update release pls config
- Update release version output to use correct variable from release-please
- *(main)* Release (#1538)

## [0.4.9] - 2026-01-19

### 🚀 Features

- Upgrade deps

### 💼 Other

- Enable intel build again for mac

### ⚙️ Miscellaneous Tasks

- Correct output keys for release version in prepare-release workflow
- *(main)* Release (#1527)

## [0.4.8] - 2026-01-16

### 🐛 Bug Fixes

- Data app not rendering (#1524)

### ⚙️ Miscellaneous Tasks

- Update dependencies and improve default implementations
- Update e2e tests config to not use http2 anymore
- *(main)* Release (#1525)

## [0.4.7] - 2026-01-15

### 🚀 Features

- Optimize query result table for large database (#1501)
- Closes #1409 research spike ide vibe coding (#1499)
- Implement observability (#1424)

### 🐛 Bug Fixes

- Upgrade deps

### 💼 Other

- *(deps)* Bump crate-ci/typos from 1.41.0 to 1.42.0 (#1510)

### 🚜 Refactor

- Slices  (#1493)

### ⚙️ Miscellaneous Tasks

- Adjust timeout settings for E2E tests in workflow
- Update some supporting components
- Release 0.4.7
- *(main)* Release (#1514)

## [0.4.6] - 2026-01-12

### 🐛 Bug Fixes

- Downgrade to bookworm to fix compatability with cube

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 4 updates (#1485)

### ⚙️ Miscellaneous Tasks

- Release 0.4.6
- *(main)* Release (#1503)

## [0.4.5] - 2026-01-08

### 🚀 Features

- Support sorting in semantic explorer (#1466)
- Recording user triggering automation run (#1460)

### 🐛 Bug Fixes

- Boolean handling for semantic filters (#1480)
- Enable x86_64 linux debug builds and update cargo commands to use release profile
- Semantic query artifact (#1494)
- Sqlite migration causing foreign key constraint issue  (#1498)

### 💼 Other

- *(deps)* Bump the prod-cargo-minor-dependencies group across 1 directory with 2 updates (#1471)
- *(deps-dev)* Bump typescript-eslint from 8.50.1 to 8.51.0 in the dev-npm-minor-dependencies group (#1469)
- Switch target to release
- *(deps-dev)* Bump globals from 16.5.0 to 17.0.0 in the dev-npm-major-dependencies group (#1487)
- *(deps)* Bump crate-ci/typos from 1.40.1 to 1.41.0 (#1483)
- *(deps)* Bump the prod-cargo-minor-dependencies group across 1 directory with 6 updates (#1488)

### 🎨 Styling

- Typos multilingual

### ⚙️ Miscellaneous Tasks

- Remove cache all crates
- Temporarily disable x86_64 linux debug builds in public nightly workflow
- Remove python support (#1490)
- Add back sqlx sqlite to sea orm migration
- *(main)* Release (#1481)

## [0.4.4] - 2026-01-01

### 🚀 Features

- Implement delete workflow run (#1476)
- Deploy to flyio (#1459)

### 🐛 Bug Fixes

- Line chart (#1464)
- Upgrade docker options for bollard
- State dir should be inferred from env (#1474)
- Chart crashing app (#1475)
- Semantic layer sidebar scroll (#1477)

### 💼 Other

- *(deps)* Bump crate-ci/typos from 1.40.0 to 1.40.1 (#1467)
- *(deps)* Bump the prod-cargo-major-dependencies group across 1 directory with 13 updates (#1472)

### 🚜 Refactor

- Error in db

### ⚙️ Miscellaneous Tasks

- Run cargo format and better manage deps (#1462)
- Update oxy docs link
- *(main)* Release (#1463)
- Release 0.4.3
- *(main)* Release (#1478)
- Bump version by hand and trigger release please again
- Release 0.4.4
- *(main)* Release (#1479)

## [0.4.1] - 2025-12-25

### 🚀 Features

- Integrate browserauth config (#1439)
- Kestra like ide (#1437)
- A2a support (#1426)

### 🐛 Bug Fixes

- Prevent path traversal attack (#1446)
- Improve left sidebar spacing and alignment (#1456)
- Bugs with filters in semantic panel and decimal not displayed correctly (#1458)

### 💼 Other

- *(deps)* Bump actions/download-artifact from 6 to 7 (#1450)
- *(deps)* Bump the prod-cargo-minor-dependencies group across 1 directory with 6 updates (#1454)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 2 updates (#1452)

### 🧪 Testing

- Enhance e2e tests for chat and IDE
- Clarify comments and ensure Files view mode is set before tests

### ⚙️ Miscellaneous Tasks

- Remove docs to unify at oxy-content repo (#1445)
- Update min consistency
- Update deps
- Enhance artifact handling and validation in workflows
- Update packages
- Update build commands to use debug target for edge
- *(main)* Release (#1448)

## [0.4.0] - 2025-12-19

### 📚 Documentation

- Add migration guide and update oxy start doc

### ⚙️ Miscellaneous Tasks

- Remove duplicated build aw
- Release 0.4.0
- *(main)* Release (#1444)

## [0.3.21] - 2025-12-18

### 🚀 Features

- Rename workflows to automations and support .automation.yml ext… (#1435)
- Closes #1352 refactor the base agent into agentic workflows (#1407)
- Add semantic explorer to ide (#1423)
- Add app files to ontology view with semantic topic connections (#1441)
- Migrate from SQLite to PostgreSQL with new command `oxy start` (#1425)

### 🐛 Bug Fixes

- Arg TimeoutLayer::with_status_code

### 💼 Other

- *(deps)* Bump actions/upload-artifact from 5 to 6 (#1428)
- *(deps)* Bump actions/cache from 4 to 5 (#1427)
- *(deps)* Bump the prod-cargo-minor-dependencies group across 1 directory with 2 updates (#1431)
- *(deps-dev)* Bump @types/node from 24.10.3 to 25.0.2 in the dev-npm-major-dependencies group (#1433)

### 🎨 Styling

- Cargo clippy

### ⚙️ Miscellaneous Tasks

- Remove darwin from build job
- Update rust version
- Upgrade deps
- Update timeout to use latest method from tower
- *(main)* Release (#1436)

## [0.3.20] - 2025-12-11

### 🚀 Features

- Enhance consistency checks with customizable prompts (#1403)
- Data app chart date handling (#1422) 
- Slack integration (#1373)

### 💼 Other

- *(deps)* Bump actions/upload-artifact from 4 to 5 (#1412)
- *(deps)* Bump crate-ci/typos from 1.39.2 to 1.40.0 (#1411)
- *(deps)* Bump the prod-cargo-minor-dependencies group across 1 directory with 10 updates (#1414)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 10 updates (#1415)

### 📚 Documentation

- Make it clear that entities have to reference dimensions (#1406)

### ⚙️ Miscellaneous Tasks

- Update web deps
- *(main)* Release (#1418)

## [0.3.19] - 2025-12-04

### 🚀 Features

- Add nightly cleanup workflow to remove old releases and Docker tags
- Add customer demo project (#1399)
- Enhance testing capabilities with JSON output and accuracy thresholds (#1401)
- Heuristic chart render (#1397)

### 🐛 Bug Fixes

- Update CODEOWNERS email to reflect new domain
- Update SHORT_SHA retrieval method in workflow to use GITHUB_SHA
- Update permissions and simplify conditional expression in public-nightly-build workflow
- Tool choice error cause by async_openai (#1395)
- Update Playwright tests to wait for network idle state and increase navigation timeout
- Can not enter space in workflow IDE (#1404)

### 🚜 Refactor

- Update E2E tests and Slack notifications; refactor SQL queries for sales analysis
- Update workspace exclude patterns to prevent unnecessary rebuilds

### 📚 Documentation

- Enhance installation instructions for Oxy CLI with edge and nightly build options

### 🧪 Testing

- Add more end-to-end tests for IDE functionality, navigation, and threads listing
- Add more end-to-end tests for IDE functionality, navigation, and threads listing (#1396)
- Enhance E2E testing setup with global setup script and test agent file
- Add cleanup step after all navigation and threads listing tests
- Refactor E2E tests to use mocked thread data and improve setup efficiency
- Enhance E2E workflow to conditionally run tests based on changesets output
- Add permissions for actions and pull-requests in Changesets job
- Integrate consistency tests in end to end (#1402)
- Correct spelling of 'temperature' in SQL comments
- Adjust backend server startup and health check timeout in E2E tests

### ⚙️ Miscellaneous Tasks

- Update CI workflows for improved environment handling and Slack notifications
- Simplify conditional expression for build-channel job in public-nightly-build workflow
- Streamline conditional expression for Docker image build in public-nightly-build workflow
- Update runner configuration to use ubuntu-slim for specific repository
- Set runner environment to ubuntu-latest in Open Source workflow
- Enhance backend server readiness checks and log output on failure
- *(main)* Release (#1400)

## [0.3.18] - 2025-11-27

### 🚀 Features

- Closes #1298 spike gui editor v2 (#1323)
- Flexible mcp (#1378)
- Add a docker-compose that serves as demo entrypoint (#1390)

### 🐛 Bug Fixes

- Break empty workflow thread page (#1383)
- Navigate to thread page after send message in the home page (#1389)
- Can not run workflow thread (#1392)
- Restrict Slack notification to specific repository on main branch failure
- Update backend server startup command to build before running

### 💼 Other

- *(deps)* Bump actions/checkout from 5 to 6 (#1385)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 3 updates (#1384)

### 🚜 Refactor

- Remove PostgreSQL client installation and backend readiness checks from E2E workflow
- Update backend server startup process in E2E workflow

### 🧪 Testing

- Enhance e2e (#1393)
- Change directory before installing Playwright browsers
- Add wait step for backend server readiness in E2E workflow
- Fix Playwright test execution
- Update backend server startup command and log PID
- Enhance E2E workflow
- Update backend server startup command to use HTTP/2 only
- Reuse cache across jobs
- Update health check URL to use HTTPS for backend server readiness
- Change test results upload condition to only on failure
- Adjust E2E test runner configuration for resource optimization

### ⚙️ Miscellaneous Tasks

- Upgrade deps
- Upgrade deps
- Remove old e2e test for onboarding
- *(main)* Release (#1387)

## [0.3.17] - 2025-11-20

### 🚀 Features

- Add copy functionality and expand/collapse feature to workflow output components (#1379)
- Deep research (#1367)

### 🐛 Bug Fixes

- Sqlite transaction (#1368)
- Github app webhook (#1362)
- Closes #1319 workflow preview with error (#1377)

### 💼 Other

- *(deps)* Bump crate-ci/typos from 1.39.0 to 1.39.2 (#1375)

### ⚙️ Miscellaneous Tasks

- Upgrade deps
- *(main)* Release (#1369)

## [0.3.16] - 2025-11-13

### 🚀 Features

- Unify semantics (#1213)
- Implement auto-expand for the last log item in OutputLogs (#1359)
- Add ScrollToBottomButton component and integrate with useSmartScroll hook
- Improve auto scrolling and add a scroll to latest (#1360)

### 🐛 Bug Fixes

- Ide save file bugs (#1355)
- Include file extension inside the duckdb schema sql (#1357)
- Sidebar bugs (#1356)

### 💼 Other

- *(deps-dev)* Bump typescript-eslint from 8.46.3 to 8.46.4 in the dev-npm-minor-dependencies group (#1354)

### 📚 Documentation

- Add sql_query inline option to execute_sql workflow type (#1363)

### 🎨 Styling

- Refactor code

### ⚙️ Miscellaneous Tasks

- Update dependencies
- *(main)* Release (#1350)

## [0.3.15] - 2025-11-09

### 🚀 Features

- Functioning v0 ontology graph (#1341)
- Snowflake row level security (#1327)

### 🐛 Bug Fixes

- Handle agent context objects with src arrays in ontology graph (#1344)
- Ide save file bugs (#1345)

### ⚙️ Miscellaneous Tasks

- Update authentication docs
- *(main)* Release (#1343)

## [0.3.14] - 2025-11-05

### 🚀 Features

- Workflow output ux updates (#1294)
- Add healthcheck endpoint (#1325)
- Add Okta authentication support and related documentation (#1328)
- Implement smart scrolling for message threads (#1330)
- Add authentication for local mode (#1340)

### 🐛 Bug Fixes

- Intermediate LLM calls during agent execution were not tracking token usage
- Intermediate LLM calls during agent execution were not tracking token usage (#1329)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 6 updates (#1336)
- *(deps)* Bump the prod-cargo-minor-dependencies group across 1 directory with 5 updates (#1338)

### 📚 Documentation

- Remove authentication docs (#1326)

### ⚙️ Miscellaneous Tasks

- Bump crates typo version
- *(main)* Release (#1324)

## [0.3.13] - 2025-10-30

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 4 updates (#1314)
- *(deps)* Bump home from 0.5.11 to 0.5.12 in the prod-cargo-minor-dependencies group across 1 directory (#1308)
- *(deps)* Bump actions/upload-artifact from 4 to 5 (#1309)
- *(deps)* Bump actions/download-artifact from 5 to 6 (#1310)
- *(deps-dev)* Bump eslint-plugin-unicorn from 61.0.2 to 62.0.0 in the dev-npm-major-dependencies group (#1311)
- *(deps)* Bump the prod-npm-minor-dependencies group across 1 directory with 11 updates (#1322)

### ⚙️ Miscellaneous Tasks

- Release 0.3.13
- *(main)* Release (#1320)

## [0.3.12] - 2025-10-29

### 🚀 Features

- Refactor semantic docs and update topic doc (#1299)
- Motherduck support (#1304)
- Db / host overrides via api `connections` param (#1300)

### 🐛 Bug Fixes

- Typing lags with long threads (#1306)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-major-dependencies group with 5 updates (#1279)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1305)

## [0.3.11] - 2025-10-23

### 🚀 Features

- Support topic default filters (#1259)

### 🐛 Bug Fixes

- Handle session variable arrays via multiple requests (#1267)

### 💼 Other

- *(deps)* Bump the prod-cargo-minor-dependencies group across 1 directory with 13 updates (#1292)
- *(deps)* Bump the prod-npm-major-dependencies group with 3 updates (#1278)
- Update Node.js base image to version 24-slim in Dockerfile

### 🚜 Refactor

- Remove Docker build and publish jobs from public release workflow

### 📚 Documentation

- Add an enterprise license README (#1289)
- Update Copilot instructions and add Cline rules for Oxy development

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1297)

## [0.3.10] - 2025-10-22

### 🐛 Bug Fixes

- Correct matrix target reference in concurrency group for Docker publish job

### ⚙️ Miscellaneous Tasks

- Release 0.3.10
- *(main)* Release (#1295)

## [0.3.9] - 2025-10-22

### 🚀 Features

- Separate stage for preparing semantic layer and avoid docker in docker (#1284)

### 🐛 Bug Fixes

- Add missing EOF and conditional closure in deployment summary step
- Domo sync fail (#1293)

### 💼 Other

- *(deps)* Bump the prod-npm-minor-dependencies group with 10 updates (#1276)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1291)

## [0.3.8] - 2025-10-22

### 🐛 Bug Fixes

- Force DECIMAL to float (#1290)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 10 updates (#1277)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1287)

## [0.3.7] - 2025-10-21

### 🚀 Features

- Support reading address and other connection info from env (#1269)
- Support now function to get current time (#1283)

### 🐛 Bug Fixes

- Cube dir isolation and clean up before rebuild (#1264)
- Agent stop on invalid topic, dimensions required in workflow task. (#1268)
- Update condition to exclude GitHub Actions from triggering move-code job
- Parsing for cube / semantic sql queries (#1270)
- Closes #1113 ide issues (#1256)
- Remove unused keys to prevent parse error (#1285)

### 💼 Other

- *(deps)* Bump actions/setup-node from 5 to 6 (#1275)

### 📚 Documentation

- Add domo documentation (#1260)

### ⚙️ Miscellaneous Tasks

- Format codes
- Update pnpm
- *(main)* Release (#1265)

## [0.3.6] - 2025-10-16

### 🚀 Features

- Clickhouse row filtering via api (#1212)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1258)

## [0.3.5] - 2025-10-15

### 🚀 Features

- Base view support (#1249)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1253)

## [0.3.4] - 2025-10-14

### 🚀 Features

- Semantic layer entities support composite keys (#1229)

### 🐛 Bug Fixes

- Semantics bug (#1237)

### 💼 Other

- *(deps)* Bump crate-ci/typos from 1.38.0 to 1.38.1 (#1236)

### 📚 Documentation

- Semantic layer docs (#1230)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1231)

## [0.3.3] - 2025-10-12

### 🚀 Features

- Use cloud flag for oxy serve (#1224)

### 🐛 Bug Fixes

- Failed to parse some valid clickhouse queries (#1217)
- Sync Now should only show when versions different (#1220)
- Update TypeScript target and lib to ES2022

### 💼 Other

- *(deps)* Bump the prod-npm-minor-dependencies group across 1 directory with 2 updates (#1223)

### ⚙️ Miscellaneous Tasks

- Format code
- Relax some deps
- *(main)* Release (#1219)

## [0.3.2] - 2025-10-08

### 🚀 Features

- Apply workspace concept (#1141)
- Semantic measure filters (#1149)
- Implement agentic workflow (#1151)
- Add sync apis for workflows (#1148)
- Omni integration (#1146)

### 💼 Other

- *(deps)* Bump crate-ci/typos from 1.36.2 to 1.36.3 (#1172)
- Reduce OS version for docker
- Need git to build deps
- *(deps)* Bump peter-evans/repository-dispatch from 3 to 4 (#1201)
- Add crates omni to build version
- *(deps)* Bump crate-ci/typos from 1.36.3 to 1.38.0 (#1203)

### 🎨 Styling

- Format

### ⚙️ Miscellaneous Tasks

- Add notes in dockercompose about app
- Upgrade rust version
- Remove unused packages
- Upgrade rust version
- Lock version fo crate ci typos
- Lock version fo crate ci typos
- Upgrade pnpm packages
- Upgrade packages
- Dont sync back pr from github actions
- Fix typo
- Add omni to linked version
- *(main)* Release (#1142)

## [0.3.1] - 2025-09-23

### 🚀 Features

- Support ask without streaming for v 0.3.x, fix apidoc page, fix apikey auth. drop custom auth (#1123)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 7 updates (#1126)
- *(deps)* Bump lewagon/wait-on-check-action from 1.4.0 to 1.4.1 (#1124)

### ⚙️ Miscellaneous Tasks

- Set fetch-depth to 0 for actions/checkout in CI jobs
- Format
- Upgrade deps
- *(main)* Release (#1137)

## [0.3.0] - 2025-09-19

### 🐛 Bug Fixes

- Ensure empty descriptions are not part of retrieval inclusions (#1117)

### ⚙️ Miscellaneous Tasks

- Release 0.3.0
- Cargo clippy
- *(main)* Release (#1118)

## [0.2.29] - 2025-09-18

### 🚀 Features

- Semantic engine api for workflow and routing agent (#1032)
- General yaml retrieval (#1108)

### 🐛 Bug Fixes

- Cube db type translation (#1109)

### 💼 Other

- *(deps)* Bump axios from 1.11.0 to 1.12.0 in the npm_and_yarn group across 1 directory (#1092)
- *(deps)* Bump actions/github-script from 7 to 8 (#1099)

### 📚 Documentation

- Add kubernetes documentation (#1094)
- Update installation method headings for clarity

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#1090)
- Update dependencies to latest versions across multiple crates
- Update dependencies in package.json
- Upgrade vite
- Release 0.2.29
- Upgrade version for oxy semantic
- Apply formatting
- *(main)* Release (#1111)

## [0.2.28] - 2025-09-10

### 🚀 Features

- Add auto reveal feature for ide sidebar (#1075)

### 🐛 Bug Fixes

- Oxy sync for clickhouse not working as expected (#1072)
- Web-app pnpm lock
- Default loop select & discard groups changes (#1071)
- Reintroduce port finding logic with attempts (#1086)
- Add git installation to Dockerfiles for dependency management

### 💼 Other

- *(deps)* Bump actions/setup-node from 4 to 5 (#1080)
- *(deps)* Bump actions/setup-python from 5 to 6 (#1079)
- Restore action setup pnpm
- *(deps-dev)* Bump vite from 6.3.5 to 6.3.6 in the npm_and_yarn group across 1 directory (#1088)

### ⚙️ Miscellaneous Tasks

- Upgrade packages versions
- Not create log file if not necessary
- Reorganize packages
- Leave pnpm caching for setup node
- *(main)* Release (#1069)

## [0.2.27] - 2025-09-03

### 🚀 Features

- Enable HTTPS and HTTP/2 support for local development (#1033)
- Add sentry to our product (#1042)
- Add VITE_SENTRY_DSN argument and environment variable to Dockerfile
- Implement responsive split pane for editor and preview, enhance layout adaptability (#1054)
- Implement usePersistedViewport hook for saving and loading workflow view state (#1058)

### 🐛 Bug Fixes

- Support Snowflake key, fix ollama (gpt-oss), and add additional debug logging (#1046)
- Ordering of items in ide sidebar (#1053)

### 💼 Other

- *(deps)* Bump the prod-npm-minor-dependencies group with 2 updates (#1064)
- *(deps-dev)* Bump lint-staged from 16.1.5 to 16.1.6 in the dev-npm-minor-dependencies group (#1061)

### 🚜 Refactor

- Expose resolve_state_dir function and update key file path resolution (#1067)

### ⚙️ Miscellaneous Tasks

- Upgrade packages
- Update packages version for frontend
- Upgrade rust version
- Update arrow version  (#1050)
- Update tooltip message
- Update icons for workflow runs
- Upgrade some packages
- Specify rust 1.89 in dockerfile
- Update frontend packages
- *(main)* Release (#1044)

## [0.2.26] - 2025-08-27

### 🚀 Features

- Support global semantics within agent context (#1040)

### ⚙️ Miscellaneous Tasks

- Cargo clippy
- *(main)* Release (#1041)

## [0.2.25] - 2025-08-21

### ⚙️ Miscellaneous Tasks

- Release 0.2.5
- *(main)* Release (#1031)

## [0.2.24] - 2025-08-21

### 🚀 Features

- Add support for headers - useful for platforms like Helicone (#996)
- Refactor retrieval-related storage + adjust epsilon filtering (#1000)
- Improve topic replay/subscribe (#1026)

### 🐛 Bug Fixes

- Titles of chart and data table are inconsistent (#1005)
- Typo in missing anthropic api key message (#998)
- Add atomic transaction for new run
- Support type conversion so postgres can work (#1024)
- Remove redundant state tracking and add stream close handling (#1029)

### 💼 Other

- *(deps)* Bump lucide-react from 0.525.0 to 0.536.0 in the prod-npm-minor-dependencies group across 1 directory (#1007)
- *(deps)* Bump actions/download-artifact from 4 to 5 (#1015)
- *(deps)* Bump actions/checkout from 4 to 5 (#1014)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 6 updates (#1012)
- *(deps)* Bump the prod-npm-minor-dependencies group with 3 updates (#1017)
- *(deps)* Bump slab from 0.4.10 to 0.4.11 in the cargo group across 1 directory (#1019)

### ⚙️ Miscellaneous Tasks

- Upgrade deps
- Upgrade deps
- Remove conditions workflow
- *(main)* Release (#1009)

## [0.2.23] - 2025-08-07

### 🚀 Features

- Workflow replay (#984)

### 🐛 Bug Fixes

- App preview validation (#993)

### ⚙️ Miscellaneous Tasks

- Update dependencies
- Update TypeScript build info version to 5.9.2
- Run formatters
- Upgrade deps
- *(main)* Release (#995)

## [0.2.22] - 2025-07-30

### 🚀 Features

- Validate vibe coded app config (#989)

### 🐛 Bug Fixes

- Follow-up question immediately show in chat (#985)
- Multiple usability errors (#988)
- Auto reconnect/stream request when document hidden (#990)
- Add ide loading state (#991)

### ⚙️ Miscellaneous Tasks

- Upgrade deps
- Upgrade deps
- *(main)* Release (#987)

## [0.2.21] - 2025-07-24

### 🚀 Features

- Oxy clean (#979)

### 🐛 Bug Fixes

- Add guard clause for user in avatar (#977)

### 💼 Other

- *(deps)* Bump the npm_and_yarn group across 1 directory with 2 updates (#976)

### ⚙️ Miscellaneous Tasks

- Upgrade frontend deps
- *(main)* Release (#978)

## [0.2.20] - 2025-07-18

### 🚀 Features

- Create new settings page (#963)

### ⚙️ Miscellaneous Tasks

- Convert all step in step map to continuous form
- Release 0.2.20
- *(main)* Release (#973)

## [0.2.19] - 2025-07-17

### 🐛 Bug Fixes

- Runtime error message not returned (#971)

### ⚙️ Miscellaneous Tasks

- Release 0.2.19
- *(main)* Release (#972)

## [0.2.18] - 2025-07-16

### 🚀 Features

- Closes #951 observability panel (#952)
- Improve error handling (#959)
- Closes #955 show artifact panel in agent preview (#956)

### 🐛 Bug Fixes

- Improve error handling and logging in app data processing
- Remove redundant logging of web app URL during shutdown
- Enhance logging configuration for better control over HTTP and database logging levels
- Sidebar footer (#962)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 1 directory with 2 updates (#950)

### 📚 Documentation

- Add api docs for thread (#961)

### 🎨 Styling

- Improve UI/UX logs page (#957)

### ⚙️ Miscellaneous Tasks

- Format code
- Upgrade pnpm
- Add database information in sql files
- Upgrade deps
- Format codes
- *(main)* Release (#954)

## [0.2.17] - 2025-07-09

### 🚀 Features

- Enhance parameter resolution with type conversion for schema validation (#941)
- Git integration/readonly mode (#915)

### 🐛 Bug Fixes

- Add back altifacts (#948)

### ⚙️ Miscellaneous Tasks

- Re-structure api services web-app (#938)
- Update frontend dependencies
- Revert change from serde yaml to serde yml
- Upgrade dependencies
- *(main)* Release (#942)

## [0.2.16] - 2025-07-02

### 🚀 Features

- Implement semantic typing (#913)
- Add user role to db and entity (#922)

### 🐛 Bug Fixes

- Openapi doc not accessible (#939)

### 💼 Other

- *(deps)* Bump dotenv from 16.6.1 to 17.0.0 in the prod-npm-major-dependencies group (#934)
- *(deps)* Bump lewagon/wait-on-check-action from 1.3.4 to 1.4.0 (#930)
- *(deps)* Bump lucide-react from 0.522.0 to 0.525.0 in the prod-npm-minor-dependencies group (#929)

### 🚜 Refactor

- Closes #910 implement first message flow with persistent ai streaming and seamless page transitions (#925)

### ⚙️ Miscellaneous Tasks

- Update all deps
- Cargo update
- Add global semantics schema and improve error handling in workflow variable serialization (#928)
- Update dependencies and rust version
- Enhance dependency management in Vite config with structured chunking (#936)
- Update pnpm
- Update dependencies in Cargo.toml
- *(main)* Release (#926)

## [0.2.15] - 2025-06-26

### 🚀 Features

- Add sidebar item for database management (#914)

### 🐛 Bug Fixes

- Artifact panel scroll height (#924)

### 💼 Other

- *(deps-dev)* Bump typescript-eslint from 8.34.1 to 8.35.0 in the dev-npm-minor-dependencies group (#919)
- *(deps)* Bump the prod-npm-minor-dependencies group with 3 updates (#916)
- Enhance commit and workflow links in environment variable parsing
- Update package manager version to pnpm@10.12.3

### 📚 Documentation

- Add docs for routing agents (#923)

### ⚙️ Miscellaneous Tasks

- Unify ci permissions
- Upgrade deps
- Change in dist should not show after build
- Release 0.2.15
- *(main)* Release (#921)

## [0.2.14] - 2025-06-20

### 🚀 Features

- Closes #848 use data app primitives to power visualize tool  (#906)

### 🐛 Bug Fixes

- Clickhouse connector panick (#909)

### 💼 Other

- Fix build script for docker simple

### ⚙️ Miscellaneous Tasks

- Reorganize api key docs
- Upgrade deps
- Format code
- *(main)* Release (#912)

## [0.2.13] - 2025-06-17

### 🚀 Features

- Token counter (#885)

### 🐛 Bug Fixes

- Apply auth for register file duckDB (#903)

### 💼 Other

- *(deps)* Bump the prod-npm-minor-dependencies group with 2 updates (#900)
- *(deps-dev)* Bump typescript-eslint from 8.34.0 to 8.34.1 in the dev-npm-minor-dependencies group (#899)
- Add simple Dockerfile and publish workflow for Docker images (#905)

### ⚙️ Miscellaneous Tasks

- Run cargo clippy fix
- *(main)* Release (#904)

## [0.2.12] - 2025-06-16

### 🚀 Features

- Closes #883 end user authentication (#884)
- Api keys support (#888)

### 🐛 Bug Fixes

- Get base url from origin header for google auth (#893)
- Logout (#894)
- Artifact view result table is big, it overrides the the sql view (#895)
- Add authorization token to fetchSSE headers (#896)

### 📚 Documentation

- Add reference architecture and improve authentication documentation (#897)

### ⚙️ Miscellaneous Tasks

- Upgrade dependencies
- Update pnpm
- *(main)* Release (#892)

## [0.2.11] - 2025-06-13

### 🚀 Features

- Sync column description and table description (#872)
- Impl error handing and migrate json streaming to sse (#876)
- Implement Cognito authentication and enhance logout functionality (#882)
- Improve cognito jwt parsing process (#889)
- Implement artifact events handler (#877)

### 🐛 Bug Fixes

- Improve logging in cloudrun (#875)
- Update log format detection for Cloud Run compatibility
- Disable ANSI output in logging for better compatibility
- Disable timestamp in cloudrun logging for cleaner output
- Jwt needs padding handler for alb
- Revert to using base64 for amazon cognito

### 💼 Other

- *(deps)* Bump the prod-npm-minor-dependencies group with 3 updates (#868)
- Add deepwiki badge for auto-reindexing (#866)
- *(deps)* Bump the prod-npm-minor-dependencies group across 1 directory with 5 updates (#886)

### 🚜 Refactor

- Simplify user info fetching and clear everything when log out (#874)
- Use json web token to decode jwt
- Implement auth-mode-specific logout handling and improve lo… (#891)

### ⚙️ Miscellaneous Tasks

- Update oxy dependencies
- Remove short SHA from nightly build manifest creation
- Remove concurrency settings from opensource workflow
- Upgrade packages
- Format and fix ci
- Update config schema
- *(main)* Release (#873)

## [0.2.10] - 2025-06-02

### 🚀 Features

- Make ai artifact unverified (#860)
- Add bulk delete api and deletion ui (#854)

### 🐛 Bug Fixes

- Support file name with space (#838)
- Markdown link color (#864)
- Unnecessary messages fetches (#865)

### 💼 Other

- *(deps)* Bump the npm_and_yarn group across 1 directory with 2 updates (#862)

### 📚 Documentation

- Add back development docs

### ⚙️ Miscellaneous Tasks

- Add concurrency settings to opensource workflow
- Update dependencies
- Cargo updates
- Expose agent api (#863)
- Update deps
- *(main)* Release (#861)

## [0.2.9] - 2025-05-29

### 🐛 Bug Fixes

- White content inside button
- Remove all Button-related text-white and apply global style
- Threads list layout (#855)

### 🚜 Refactor

- Simply pagination logic

### ⚙️ Miscellaneous Tasks

- Release 0.2.9
- *(main)* Release (#853)

## [0.2.8] - 2025-05-29

### 🐛 Bug Fixes

- Hotfix case when there are only 2 pages

### ⚙️ Miscellaneous Tasks

- Release 0.2.8
- *(main)* Release (#852)

## [0.2.7] - 2025-05-29

### 🚀 Features

- Memory and n-threads chat (#828)
- Adds paginated thread API and virtualized thread list (#839)
- Add database sync/build API and oxy sync oxy build to the frontend  (#850)
- Improve app usability (#843)

### ⚙️ Miscellaneous Tasks

- N threads ui enhancement (#841)
- Cargo fix and fmt
- Update packages
- *(main)* Release (#840)

## [0.2.6] - 2025-05-27

### 🚀 Features

- User isolation & iap authentication (#827)

### 🐛 Bug Fixes

- Custom migration on sqlite dialect (#835)

### 💼 Other

- *(deps)* Bump the prod-npm-minor-dependencies group with 3 updates (#829)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 2 updates (#830)
- *(deps)* Bump the npm_and_yarn group across 1 directory with 2 updates (#833)

### ⚙️ Miscellaneous Tasks

- Release 0.2.6
- Upgrade deps uuid
- Update pnpm lock
- Resize ava (#836)
- *(main)* Release (#826)

## [0.2.5] - 2025-05-23

### 🐛 Bug Fixes

- Improve delete handling in FileNode and DirNode components (#824)

### ⚙️ Miscellaneous Tasks

- Avoid using native tls
- Release 0.2.5
- *(main)* Release (#825)

## [0.2.4] - 2025-05-23

### 🚀 Features

- Add styling for thread not found
- Closes #803 create file, edit file name, remove file in ide (#811)

### 🐛 Bug Fixes

- Typo in artifact tooltip (#821)
- Reduce amount of logs for http logging  (#823)

### 📚 Documentation

- Improve docs
- Add ec2 instance setup docs
- Update Docker image version to 0.2.3 in deployment guide

### ⚙️ Miscellaneous Tasks

- Remove view artifact functionality
- Opensource on click
- Release 0.2.4
- *(main)* Release (#820)

## [0.2.3] - 2025-05-22

### 🚀 Features

- Hide data app (#800)
- Unify all into thread (#802)
- Support download query result csv (#810)
- Save query to workflow (#809)
- Add skipped files and overwritten files tracking & add docs and test for oxy sync (#808)
- Implement synthesize step for routing agent (#814)
- Improve page loading state (#816)

### 🐛 Bug Fixes

- Sql type not return in thread (#817)
- Page layout with thread references (#818)

### 💼 Other

- *(deps)* Bump the prod-npm-minor-dependencies group with 2 updates (#806)
- Add docker nightly build
- Build multi arch docker

### 📚 Documentation

- Add docs for deployment
- Add docker deployment
- Reorganize mermaid chart and deployment steps
- Reorganize docs folder
- Avoid using latest tag for docker
- Remove duplicate first-level headings
- Improve docs
- Keep completing docs
- Updates docs
- Update chart
- Update documentation
- Reorganize deployment docs
- Reorganize docs
- Reorganize docs
- Remove commented redirection in error handling for Docker and reverse proxY

### ⚙️ Miscellaneous Tasks

- Update web deps
- Update frontend deps
- Cargo fix
- Set docker tag as version
- Update Radix UI and other dependencies to latest versions
- Add arch key to concurrency to avoid jobs cancelling
- Fix docker build on matrix
- Update packages
- *(main)* Release (#801)

## [0.2.2] - 2025-05-19

### 🚀 Features

- Table render to follow json value format (#785)

### 🐛 Bug Fixes

- Oxy test relative path (#783)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#786)

## [0.2.1] - 2025-05-16

### 🚀 Features

- Unified structured logging for oxy (#776)
- Improve workflow diagram (#759)

### 🐛 Bug Fixes

- Add scrollbar to query box (#775)
- Can not render vega chart (#780)

### 💼 Other

- *(deps-dev)* Bump lint-staged from 15.5.2 to 16.0.0 in the dev-npm-major-dependencies group across 1 directory (#769)

### 🚜 Refactor

- Unify stdout and file logging through appender (#778)

### 📚 Documentation

- Add debugging docs and reorganize docs folder

### ⚙️ Miscellaneous Tasks

- Update cargo deps
- Cargo fix
- Add vite build to CI
- Bump version of pnpm
- *(main)* Release (#777)

## [0.2.0] - 2025-05-13

### 💼 Other

- *(deps)* Bump the prod-npm-minor-dependencies group across 1 directory with 10 updates (#768)
- *(deps)* Bump fpicalausa/remove-stale-branches from 2.3.0 to 2.4.0 (#760)

### 📚 Documentation

- Add link to internal wiki for additional documentation

### ⚙️ Miscellaneous Tasks

- Add workflow_dispatch input for branch synchronization
- Comment out push event triggers in workflow
- Update condition for move-code job to include workflow_dispatch event
- Restore push event triggers in workflow and update condition for move-code job
- Release 0.2.0
- *(main)* Release (#770)

## [0.1.23] - 2025-05-08

### 🐛 Bug Fixes

- Re-add vega

### ⚙️ Miscellaneous Tasks

- Release 0.1.23
- *(main)* Release (#758)

## [0.1.22] - 2025-05-08

### 💼 Other

- *(deps)* Bump the npm_and_yarn group across 1 directory with 2 updates (#749)
- Add error boundary to data app page to prevent crashes (#754)
- *(deps)* Bump the prod-npm-minor-dependencies group across 1 directory with 3 updates (#753)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 1 directory with 6 updates (#752)
- Disable builder toggle when builder agent is not available (#755)

### 📚 Documentation

- Add docs for data apps
- Add link to deep wiki

### ⚙️ Miscellaneous Tasks

- Remove some unused packages
- *(main)* Release (#757)

## [0.1.21] - 2025-05-07

### 🚀 Features

- Add login, logout and user information (#663)
- Estimate cost before running query for biquery (#669)
- Persist chart in chart dir and refactor statedir (#668)
- Support execute query generated from Omni semantic model (#664)
- Add data app support (#678)
- Closes #661 SQL and YAML editor (#662)
- Cache assests (#707)
- Support data app live editor (#711)
- Data app editor enhancement (#712)
- Extend oxy make to support bigquery / support multiple datasets in bigquery (#683)
- Closes #690 dark theme for sidebar, main app experience (#713)
- New color for our app (#727)
- Closes #695 output panel for workflow (#740)
- Psudo data app vibe coding (#729)
- Add is_partition_key flag to semantic dimensions (#738)
- Improve UI/UX tasks, app sidebar (#745)
- Add duckdb schema exploration (#719)
- Add example data app to sleep data example (#748)

### 🐛 Bug Fixes

- Improve dry run query parsing and update logging level to debug
- Docs missing group name
- Update job names and rustfmt-check version in CI workflow
- Update CI job to use aws runner for testing
- Update CI workflow to use custom profile for cargo commands
- Chart fails to render (#706)
- Duckdb init multiple times (#708)
- Bar chart loading (#709)
- Ensure scrollbar always appear on the right hand side (#710)
- Chart readability (#728)
- Visual fixes (#741)
- UI bugs always stuck at Fail to load app (#747)

### 💼 Other

- *(deps)* Bump react-router from 7.5.1 to 7.5.2 in the npm_and_yarn group (#673)
- *(deps)* Bump the npm_and_yarn group across 1 directory with 2 updates (#670)
- *(deps-dev)* Bump eslint-plugin-unicorn from 58.0.0 to 59.0.0 in the dev-npm-major-dependencies group (#686)
- *(deps)* Bump @radix-ui/react-tabs from 1.1.8 to 1.1.9 in the prod-npm-minor-dependencies group across 1 directory (#698)
- *(deps-dev)* Bump vite from 6.3.3 to 6.3.4 in the npm_and_yarn group (#716)
- *(deps-dev)* Bump vite from 6.3.3 to 6.3.4 in /web-app in the npm_and_yarn group across 1 directory (#715)
- Replace default linker with mold (#714)
- *(deps)* Bump the prod-npm-minor-dependencies group with 18 updates (#732)
- *(deps)* Bump the prod-npm-major-dependencies group with 2 updates (#734)
- *(deps-dev)* Bump @types/node from 22.15.11 to 22.15.12 in the dev-npm-minor-dependencies group across 1 directory (#737)

### 🚜 Refactor

- Consolidate cargo check and test jobs into a single workflow step

### 🧪 Testing

- Fix some test result

### ⚙️ Miscellaneous Tasks

- Use default cargo opt level
- Move the /not_signed_in route into mainlayout
- Set base for app
- Change from database url to oxy database url
- Update some typos
- Make tests pass
- Update json schema
- Remove unused function since we dont have sensitive files
- Update CI workflow  (#682)
- Format codes
- Trigger ci build
- Update CI workflow to use cargo run for schema checks and adjust profile settings
- Update cargo check and test job to use matrix for instance sizing
- Try new version of rust cache
- Trigger test run
- Remove yarn lock
- Try optimization with buildspecs override
- Try optimization using buildspec yml
- Try optimization using buildspec yml
- Update buildspec.yml and Cargo.toml for improved workspace setup
- Migrate from aws codebuild due to issue with caching
- Disable comment on pr for workflow telemetry
- Update axum dependency to version 0.8.4
- Update examples
- Update dependencies
- Remove some errors in chart
- Update cargo lock file
- Add explicit type annotations for entry and model to resolve type inference errors
- Run cargo fix and cargo fmt
- Run cargo fix
- Cache data file (#742)
- Use duckdb wasm from cdn for web (#743)
- Hide builder agent from agent list (#744)
- *(main)* Release (#667)

## [0.1.20] - 2025-04-22

### 💼 Other

- *(deps)* Bump docker/login-action from 2 to 3 (#644)
- *(deps)* Bump the prod-npm-minor-dependencies group with 16 updates (#645)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 4 updates (#646)
- *(deps)* Bump the prod-npm-minor-dependencies group with 2 updates (#656)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 4 updates (#660)

### ⚙️ Miscellaneous Tasks

- Update json schema
- Add launch json file for easier debugging
- Ignore changes to launch.json
- Remove optimization level customization
- Reset level of optimization for profiles
- Update dependencies
- Update dependabot config
- Refine cargo directories in dependabot config
- Simplify cargo directories in dependabot config
- Revert examples to 4o to optimize cost when testing
- Upgrade pnpm to 10.9.0
- Reduce opt level to 0 for dev
- Change rustls backend to aws lc
- Release 0.1.20
- *(main)* Release (#643)

## [0.1.19] - 2025-04-18

### 🐛 Bug Fixes

- Fallback to single sql type when cache key found (#641)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#640)

## [0.1.18] - 2025-04-18

### 🐛 Bug Fixes

- Improve visualize tool output (#638)

### ⚙️ Miscellaneous Tasks

- Allow nightly build to share cache with other releases
- *(main)* Release (#639)

## [0.1.17] - 2025-04-17

### 🐛 Bug Fixes

- Update MCP server log message to include localhost URL

### ⚙️ Miscellaneous Tasks

- Remove warning because it will run again & again
- *(main)* Release (#637)

## [0.1.16] - 2025-04-17

### 🐛 Bug Fixes

- Force using ring as default for rustls

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#636)

## [0.1.15] - 2025-04-17

### 🚀 Features

- Dockerize oxy and enable postgres as a data backend (#632)

### 🐛 Bug Fixes

- Always set current dir to project path for mcp stdio, force web server to be started in project path (#634)

### 💼 Other

- *(deps-dev)* Bump vite from 6.3.0 to 6.3.1 in /web-app in the npm_and_yarn group across 1 directory (#633)

### 📚 Documentation

- Fix BigQuery requires the dataset field

### ⚙️ Miscellaneous Tasks

- Remove last release sha
- Add save-if condition for caching in workflows
- Remove cache-on-failure option from cargo cache steps
- Upgrade deps
- *(main)* Release (#635)

## [0.1.14] - 2025-04-17

### 🚀 Features

- #573 Visualization meta issue (#590)
- Handle bigquery source directly and increase timeout (#622)
- Allow agents to execute workflows (#618)
- Closes #630 Improve agent loading state (#631)
- Implement stream retry (#629)

### 🐛 Bug Fixes

- Mcp sse not working
- Using api_key in azure (#627)
- Add structured response description (#628)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 6 updates (#612)
- *(deps)* Bump the prod-npm-minor-dependencies group with 20 updates (#611)
- *(deps-dev)* Bump vite from 6.2.6 to 6.3.0 in /web-app in the npm_and_yarn group across 1 directory (#624)

### 📚 Documentation

- Update clickhouse.mdx
- Update clickhouse.mdx
- Update postgres.mdx
- Update redshift.mdx
- Update snowflake.mdx
- Update docs (#626)

### ⚙️ Miscellaneous Tasks

- Adjust workflow to create cache differently
- Remove `builders` flag, remove intermediate funcs and legacy code (#614)
- Update TypeScript build info and pnpm
- Update dependencies in Cargo.toml
- Update json schemas
- *(main)* Release (#619)
- *(main)* Release (#620)
- Update all 4o to 4.1 (#625)
- Release 0.1.14
- Fix release-please
- Fix release-please
- *(main)* Release (#623)

## [0.1.12] - 2025-04-14

### 🚀 Features

- Support multiple embed documents for a sql file (#605)

### ⚙️ Miscellaneous Tasks

- *(main)* Release (#607)

## [0.1.11] - 2025-04-11

### 🚀 Features

- Add Anthropic/Claude model support (#582)
- Add more information to build
- Arm linux build
- Improve embedding (#593)
- Add openapi docs for customer facing API (#589)
- Navigate to subworkflow (#601)

### 🐛 Bug Fixes

- Update installation command for nightly release to include -L flag

### 💼 Other

- *(deps)* Bump crossbeam-channel from 0.5.14 to 0.5.15 in the cargo group across 1 directory (#591)
- *(deps-dev)* Bump vite from 6.2.5 to 6.2.6 in the npm_and_yarn group (#597)
- *(deps-dev)* Bump vite from 6.2.5 to 6.2.6 in /web-app in the npm_and_yarn group across 1 directory (#595)
- *(deps)* Bump crossbeam-channel from 0.5.14 to 0.5.15 in the cargo group across 1 directory (#592)

### ⚙️ Miscellaneous Tasks

- Cargo clippy
- Update schemas
- Re-architect executable (#499)
- Typo in feature
- Allow nightly release to be published when run manually
- Lock rust version for nightly build
- Switch internal release job to warp build
- *(main)* Release (#588)

## [0.1.10] - 2025-04-08

### 🚀 Features

- Nightly build for oxy (#568)
- Enhance nightly build script with unzip validation and error handling
- Update nightly build trigger conditions for scheduled and manual workflows
- Render condition task in workflow diagram (#578)
- #524 Build testing UI (#556)

### 🐛 Bug Fixes

- Update markdown links in workflow announcements for better readability
- Oxy panic and exit silently, load .env from project path when running mcp (#584)
- Ts typing (#585)

### 💼 Other

- *(deps)* Bump openssl from 0.10.71 to 0.10.72 in the cargo group across 1 directory (#569)
- *(deps)* Bump openssl from 0.10.71 to 0.10.72 in the cargo group across 1 directory (#570)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 9 updates (#575)
- *(deps)* Bump the prod-npm-minor-dependencies group with 8 updates (#576)
- *(deps)* Bump actions/create-github-app-token from 1 to 2 (#574)
- Unhide revert section in release-please configuration
- *(deps)* Bump tokio from 1.44.1 to 1.44.2 in the cargo group across 1 directory (#580)
- *(deps-dev)* Bump typescript-eslint from 8.29.0 to 8.29.1 in the dev-npm-minor-dependencies group (#579)

### 📚 Documentation

- Update internal and public docs

### ⚙️ Miscellaneous Tasks

- Fix markdown link when sending release announcement to slack
- Update release nightly workflow
- Update nightly build
- Fix condition for ubuntu
- Support installing oxy with sudo
- *(main)* Release (#583)
- *(main)* Release (#587)

## [0.1.9] - 2025-04-04

### 🚀 Features

- Refactor & stabilize mcp server (#560)
- Add workflow diagram control (#567)

### 🐛 Bug Fixes

- Source overflow when query is too long (#557)
- Agent datetime awareness (#558)
- Context value serialization fail (#566)

### 💼 Other

- *(deps-dev)* Bump vite from 6.2.4 to 6.2.5 in the npm_and_yarn group (#565)
- *(deps-dev)* Bump vite from 6.2.4 to 6.2.5 in /web-app in the npm_and_yarn group across 1 directory (#561)

### 📚 Documentation

- Mcp server (#563)

### ⚙️ Miscellaneous Tasks

- Update json schemas
- *(main)* Release (#555)
- Improve slack message
- Adjust fruit sales report workflow description
- Add descriptions to all example workflow
- *(main)* Release (#559)

## [0.1.8] - 2025-04-02

### 🚀 Features

- #518 implement if else logic for our yaml (#535)
- #550 support Jinja filters and data transformation for referenced variable (#554)
- *(beta)* Mcp server and improvements to web server (#553)

### 🐛 Bug Fixes

- Sort agent alphabetically and dont allow message to be sent if form is empty (#552)

### 💼 Other

- Add GitHub App token creation and repository dispatch for oxy_release event
- *(deps)* Bump tailwind-merge from 3.0.2 to 3.1.0 in the prod-npm-minor-dependencies group (#549)
- *(deps-dev)* Bump typescript-eslint from 8.28.0 to 8.29.0 in the dev-npm-minor-dependencies group (#548)

### ⚙️ Miscellaneous Tasks

- Add a public release announcement
- *(main)* Release (#551)

## [0.1.7] - 2025-03-31

### 🚀 Features

- Oxy make (#538)
- Add port support for serve (#540)

### 💼 Other

- *(deps)* Bump fpicalausa/remove-stale-branches from 2.2.0 to 2.3.0 (#542)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 2 updates (#544)
- *(deps-dev)* Bump vite from 6.2.3 to 6.2.4 in /web-app in the npm_and_yarn group across 1 directory (#545)
- *(deps)* Bump the prod-npm-minor-dependencies group with 13 updates (#543)

### 🚜 Refactor

- Remove agent configuration and update database handling in CLI

### ⚙️ Miscellaneous Tasks

- Run CI with example empty gemini api key
- Remove comments from json
- *(main)* Release (#541)

## [0.1.6] - 2025-03-28

### 🚀 Features

- Support running api and web on same port (#536)

### ⚙️ Miscellaneous Tasks

- Refine public release changelog
- *(main)* Release (#537)

## [0.1.5] - 2025-03-28

### 🚀 Features

- Enhance query ref ui (#509)
- Add clickhouse & mysql support (#508)
- #510 delete thread (#520)
- Gemini support (#521)
- Self-update to check for latest update (closes #132) (#525)
- Delete all threads (#526)
- Support snowflake and read env from .env (#527)

### 🐛 Bug Fixes

- *(#410)* Handling of multibytes char inside pluralizer (#522)
- Figure out another port when one is busy (#528)
- Get schema not working for snowflake (#534)

### 💼 Other

- *(deps)* Bump the prod-npm-minor-dependencies group with 7 updates (#513)
- *(deps-dev)* Bump eslint-plugin-unicorn from 57.0.0 to 58.0.0 in the dev-npm-major-dependencies group (#515)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 1 directory with 9 updates (#517)
- Improve build time for lancedb by static linking
- Add note for arrow version
- *(deps)* Bump axios from 1.8.3 to 1.8.4 in /web-app in the npm_and_yarn group across 1 directory (#516)
- *(deps-dev)* Bump typescript-eslint from 8.27.0 to 8.28.0 in the dev-npm-minor-dependencies group (#519)

### 📚 Documentation

- Add instruction on how to use docker compose
- Add docs for cache, fix #512 (#523)

### ⚙️ Miscellaneous Tasks

- Change from onyx to oxy in release event
- Remove unused copybara_options from GitHub Actions workflow
- Add web-app to release please
- Enhance release workflows with unified changelog handling
- Update pnpm
- Update lancedb
- Update support information
- Remove default agent and add default db (#529)
- Change gemini vendor to google (#532)
- Remove clickhouse password because clickhouse does not have one
- *(main)* Release (#511)
- Build on lower ubuntu to have wider glibc compat

## [0.1.4] - 2025-03-21

### 🚀 Features

- Add sql query reference to agent answer (#502)
- Improve workflow output rendering (#504)

### 🐛 Bug Fixes

- Add missing header text (#500)
- Workflow gets highlighted when in thread page (#501)
- Broken link (#506)
- Update pull request permissions in CI workflow

### 📚 Documentation

- Add v0 getting started guide (#503)

### ⚙️ Miscellaneous Tasks

- Update permission for repository dispatch
- *(main)* Release (#507)

## [0.1.3] - 2025-03-18

### 🐛 Bug Fixes

- Load agent with answer (#492)
- Agent sql execution is not logged (#494)

### 📚 Documentation

- Add documentation for different databases (#491)
- Add serve, and update installation instructions (#496)
- Update link reference

### ⚙️ Miscellaneous Tasks

- Remove some space so tests can run successfully
- Enhance workflows
- Update concurrency group name in public release workflow
- Update permissions for pull-requests in clean-up-branches workflow
- Update video on readme
- Update concurrency group names in CI workflow
- Improve move code workflow
- Add workflow to trigger Homebrew update on new releases (#493)
- Remove tauri app
- Restore check for opensource
- Update Homebrew workflow to trigger on released and published events
- Collect workflow telemetry
- Remove reference to sample repo
- *(main)* Release (#495)

## [0.1.2] - 2025-03-18

### 🚀 Features

- Edit workflow (#351)
- #440 setup shadcn, implement layout & siderbar (#441)
- Closes #392 be able to run things multiple times and use consistent re… (#406)
- Add postgres connection  (#439)
- Support redshift (#445)
- Run and show workflow output + remove panda css and use shadcn in workflow diagram (#452)
- #442 implement chat & agent components (#443)
- Render sub-workflow variables before passing in (#455)
- Remove pandacss and unuse components (#456)
- Make workflow ui consistent with agent (#472)

### 🐛 Bug Fixes

- Update repository links to point to the main onyx repository
- Pass variable in as context into test (#453)
- Run workflow api (#458)
- Missing quote (#480)
- Broken formatting (#481)

### 💼 Other

- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 7 updates (#435)
- *(deps)* Bump the prod-npm-minor-dependencies group across 1 directory with 8 updates (#438)
- *(deps)* Bump remark-directive from 3.0.1 to 4.0.0 in the prod-npm-major-dependencies group (#436)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 8 updates (#448)
- *(deps)* Bump axios from 1.8.1 to 1.8.2 in the npm_and_yarn group (#449)
- *(deps)* Bump axios from 1.7.9 to 1.8.2 in /web-app in the npm_and_yarn group across 1 directory (#450)
- *(deps)* Bump the prod-npm-minor-dependencies group across 1 directory with 8 updates (#451)
- *(deps)* Bump the prod-npm-minor-dependencies group with 9 updates (#470)
- *(deps-dev)* Bump vite from 6.2.1 to 6.2.2 in the dev-npm-minor-dependencies group (#471)
- *(deps)* Bump axios from 1.8.2 to 1.8.3 in /web-app in the npm_and_yarn group across 1 directory (#468)
- *(deps-dev)* Bump @types/react from 19.0.10 to 19.0.11 in the dev-npm-minor-dependencies group (#484)

### 🚜 Refactor

- Remove tauri and use native modules (#446)

### 📚 Documentation

- Add alternative installation method
- Add internal docs for release process and instruction  (#437)
- Workflow variables, workflow task types, variable override (#460)
- Fix changes to oxy; remove outdated docs (#479)
- Update installation command URL in README
- Add badges and license section to README
- Update logo and remove outdated contribution info (#490)

### ⚙️ Miscellaneous Tasks

- Update installation script to work with latest version
- Generate release notes and update changelog in public release workflow
- Update public release workflow to auto trigger on version tags
- Refactor config to support multiple backends (#409)
- Update pnpm install command to use --prefer-frozen-lockfile
- Fix check not run when pr ready
- Split up examples and sample project (#433)
- Update docs and failing test
- Add 'dataset' property to JSON schemas and update required fields
- Remove desktop app build pipeline (rust backend) (#444)
- Fix test fail with steps -> tasks
- Enable cache on failure for cargo cache preparation
- Update command to check JSON schemas in CI workflow
- Update wording in consistency test output (#459)
- Fix pnpm lock conflict remaining (#463)
- Auto format markdown
- Auto format markdown and mdx
- Auto format markdown and mdx
- Allow the use of github markdown format
- Workflow api refactoring (#465)
- Open source the web ui
- Upgrade dependencies
- Upgrade deps
- Consensus runs -> consistency runs (#474)
- Update deps
- Rename to oxy
- Continue moving to oxy
- Update references from Onyx to Oxy in documentation and UI
- Update oxy logo (#478)
- Apply oxy tech domain
- Remove remark for markdown
- Remove remark for markdown
- Update docs logo (#482)
- Update Rust edition to 2024 and add rust version
- Add rust-version to workspace configuration in Cargo.toml files
- Add concurrency settings to CI jobs in workflow configuration
- *(main)* Release (#432)

## [0.1.1] - 2025-03-01

### 🚀 Features

- Feat: add fully functional demo with workflow, testing, agent  (#430)

### ⚙️ Miscellaneous Tasks

- Release 0.1.1
- *(main)* Release (#431)

## [0.1.0] - 2025-02-28

### 🚀 Features

- Include db schemas into instruction
- Integrate tools
- Improve aesthetic
- Implement vector search
- Reorganize config
- Scaffolding app
- Support ollama
- Rearrange llm configuration and update defaults config
- Add workflow execution
- Implement generic tool types
- Implement onyx validate
- Move system instructions to upper level
- Change scope -> data and support multiple paths
- Add basic retry support
- Show dir project
- Sort dir
- Install script
- Add list agents api
- Stream answer
- Support execute_sql step
- Support path expansion for project_path of defaults (#57)
- Support conversation with agents
- Add agent updated_at, fix conversation not found
- Agent updated at
- Dynamic based on the local time
- Remove makefile and use turbo
- Truncate to max 100 rows by default
- Add legacy color support (close #77) (#82)
- Support sequential loop and formatter
- Support nested loop
- Turn sequential output into vec
- Improve j2 context to provide better templating
- Use vendored native-tls so we dont mess with local ssl on different linux systems (#97)
- Support building windows binary
- Anonymize data
- Implement pluralize and case_insensitive
- Print deanonymized output
- Make it so tables are responsive in terminal #95
- Add table output type
- Add json schema to loop
- Clean up python projects
- Narrow down mac os x deployment MACOSX_DEPLOYMENT_TARGET
- Support mapping anonymization (#153)
- Prep for semantic release automatically (#158)
- Add changelog
- Remove action rust lang because it makes caching harder (#160)
- Retry  #158 automatic release  by combining release-plz and release-please (#161)
- *(ENG-1167)* Separate out queries from tool context rename as context (#171)
- *(ENG-1171)* Allow for default warehouse argument in configyml (#174)
- Support taking in onyx version for instllation script
- Add release please boostrap
- Eng-1170 Support semantic models
- Add api url for openai model to support azure openai (#184)
- Hybrid search (#192)
- Improve logging and error handling (#209)
- Refactor context (#211)
- Implement execution progress (#229)
- Add integration tests (#219)
- *(eng-1173)* Support export argument on workflow steps (#198)
- Eng-1175 Create desktop app with Tauri (#233)
- Rename app to onyx-desktop and update dependencies in Cargo files
- Add installation script for Onyx with support for Linux and macOS (#284)
- Apply copybara to publish an opensource version of onyx (#293)
- Enhance GitHub Actions workflow to retrieve GitHub App User ID and update checkout action
- Create project selection and view project file tree (#283)
- Support caching for generated queries inside workflows (#290)
- Include some build args to ensure onyxpy build succeed with cargo build
- Update to new filesystem format, and use new positioning (#323)
- Add enabled key under cache key (#322)
- Re-organize everything to prep for opensource (#296)
- Build file tree extended functionalities (#311)
- Render workflow (#335)
- Add download component to our docs (#345)
- #305 Chat UI for Agent (#346)
- #382 the execute_sql step within workflows works should apply Jinja context from the workflow (#383)
- #308 Render Agent yaml config to desktop app UI (#372)
- Subworkflow and workflow variables new (#407)

### 🐛 Bug Fixes

- Remove deprecated model
- Typo in default config file
- Limit content passed to openai
- Resolve conflic
- Bugs
- Merge main
- Merge main
- Expected reference to Pathbuf, found Pathbuf error; also some auto-linting
- Dialect isn't valid (should be type)
- Add pnpm install to ensure deps are installed
- Add version for rust toolchain
- Install libssl dev on some platforms
- Build commands
- Dependency installation
- Openssl for linux
- Error: variant `Text` is never constructed
- Missing typo
- Build
- Merge main
- Merge main
- Move git config upward
- Remove path when checking out
- Credentials for github action
- Script should support arm mac
- Naming
- Format
- Conflict
- Conflict
- Format
- Coversation not found
- Default env
- Default database
- Web-app dist in binary
- Web-app dist in binary
- Web-app dist in binary (#64)
- Web-app dist in binary
- Remove unuse code
- Add fallback to index.html web-app
- Format
- Support all type
- Format
- Use comfy_table
- Use comfy_table
- Use comfy_table
- Fmt and remove unuse code
- Resolve conflic
- Correct filename casing for banner.png
- Revert back to ubuntu latest
- Remove search files feature
- Resolve code review
- Symlink should not be replaced by folder
- Onyx serve json->markdown format
- Remove exmaple config
- Merge main
- Print the result table even batches null
- Set-output command is deprecated and will be disabled soon
- Add format and add remote url to config.json
- Public release file patterns
- Merge main
- Clean code
- Typo, unuse code
- Only show footer when total_column > displayed_column
- Update all config file
- Remove unuse code
- Bug load agent name
- Fmt
- Workflow for release
- Merge main
- Merge main
- Add extension module so cargo build succeeds
- Merge main
- Refactor code problems with cargo
- Build error after upgrading react and types/react
- Serve with agent relative path (#150)
- Remove extra idx from keyword replacement (#157)
- Installation script missing arm64
- Bugs get ctx
- Bugs get ctx
- Clean code
- Clean code
- Clean code
- Merge main
- Conflict main
- Conflict main
- Code review
- Key_path should not be a required argument when warehouse.type = duckdb (#193)
- Update to onyx run syntax (#212)
- Validate result not showed on error (#213)
- Add JSON schema validation step to CI workflows
- Export panic when execute_sql failed (#246)
- Correct syntax for moving tauri assets in release workflow
- Update tauri asset movement in release workflow for correct handling
- Prefix artifact names with 'tauri-' and 'cli-' in release workflow
- Update SSH key reference in GitHub Actions workflow for Copybara
- Correct committer format in GitHub Actions workflow for opensource publishing
- Update lint-staged command to handle scheduled events differently
- Enable caching for all Rust crates in CI workflows
- Workaround for release please issue
- Workaround for release please issue
- Workaround for release please issue
- Workaround for release please issue
- Workaround for release please issue
- Workaround for release please issue
- Update Windows DIST path to correct directory
- Handle onyx init when no config is found (#340)
- Refactor cache into executor (#337)
- Remove unnecessary props and clean up default display in system config
- Lock duckdb version (#350)
- Ensure all packages are released together
- Lint errors (#353)
- Update push_move condition in GitHub Actions workflow
- Improve push_exclude condition in GitHub Actions workflow
- Run lint-staged in quiet mode during pre-commit hook
- Update push_exclude and push_move conditions in GitHub Actions workflow
- Update pr_exclude conditions in GitHub Actions workflow
- Update pr_exclude conditions and add copybara options in GitHub Actions workflow
- Remove destination branch and update push_exclude conditions in GitHub Actions workflow
- Remove copybara options from GitHub Actions workflow
- Update pr_exclude conditions in GitHub Actions workflow to include additional paths
- Update copybara action to use a different version in GitHub Actions workflow
- Remove release notes formatting steps from GitHub Actions workflow
- Update conditions for changelog and schema generation in workflows
- Update pr_move conditions in GitHub Actions workflow for better path handling
- Update pr_exclude conditions in GitHub Actions workflow and add opensource folder to .gitignore
- Correct pr_exclude pattern and add pr_move conditions in GitHub Actions workflow
- Update pr_exclude pattern to include onyx-desktop opensource folder in GitHub Actions workflow
- Refine pr_exclude pattern in GitHub Actions workflow for onyx-desktop
- Update pr_exclude pattern for onyx-desktop in GitHub Actions workflow
- Update push_exclude and pr_exclude patterns in GitHub Actions workflow for onyx-desktop
- Emojis with variant selector break tabled (#370)
- #373 chat with agent (#374)
- #376 fix issue where the released desktop version cannot connect to the database (#377)
- Ensure all packages are released together
- Classname is removed for markdown plugin
- Add sample project file

### 💼 Other

- Move web app dist to the right folder
- Enable cargo check to run with the right tools
- Move web-app/dist directory during CI workflow
- Move web-app/dist directory during CI workflow
- Add support for cross-compilation in release workflow
- Ensure release is always tagged
- Use app token for release workflow
- Update script
- Switch to nightly build instead
- Remove mv folder
- Update onyx version to 0.1.4
- Remove pnpm cache setup from release workflow
- Typo with cargo zig build
- Try building with older ubuntu version
- Enable windows build (#117)
- *(deps)* Bump tokio from 1.41.0 to 1.41.1 (#120)
- *(deps-dev)* Bump prettier from 3.3.3 to 3.4.1 (#127)
- *(deps)* Bump axum from 0.7.7 to 0.7.9 (#122)
- *(deps-dev)* Bump eslint-plugin-sonarjs from 2.0.4 to 3.0.0 (#123)
- *(deps)* Bump minijinja from 2.4.0 to 2.5.0 (#121)
- *(deps)* Bump backon from 1.2.0 to 1.3.0 (#119)
- *(deps)* Bump rsa from 0.9.6 to 0.9.7 in the cargo group (#115)
- *(deps-dev)* Bump @commitlint/cli from 19.5.0 to 19.6.0 (#125)
- *(deps)* Bump match-sorter from 7.0.0 to 8.0.0 (#124)
- Add gen config schema to release step
- *(deps)* Bump pyo3 from 0.23.2 to 0.23.3 in the cargo group (#146)
- *(deps)* Bump chrono from 0.4.38 to 0.4.39 (#140)
- *(deps-dev)* Bump globals from 15.12.0 to 15.13.0 (#137)
- *(deps-dev)* Bump eslint-plugin-promise from 7.1.0 to 7.2.1 (#135)
- *(deps)* Bump react and @types/react (#136)
- *(deps)* Bump react-dom and @types/react-dom (#138)
- *(deps-dev)* Bump vite from 5.4.11 to 6.0.3
- *(deps-dev)* Bump vite from 5.4.11 to 6.0.3
- *(deps-dev)* Bump lint-staged from 15.2.10 to 15.2.11 (#162)
- *(deps-dev)* Bump @types/node from 20.17.6 to 22.10.2 (#164)
- *(deps)* Bump home from 0.5.9 to 0.5.11 (#168)
- *(deps)* Bump ahooks from 3.8.1 to 3.8.4 (#166)
- *(deps-dev)* Bump eslint-plugin-react-refresh from 0.4.14 to 0.4.16 (#163)
- *(deps)* Bump async-openai from 0.24.1 to 0.26.0 (#167)
- *(deps-dev)* Bump prettier from 3.4.1 to 3.4.2 (#165)
- *(deps)* Bump thiserror from 1.0.69 to 2.0.7 (#170)
- *(deps)* Bump garde from 0.20.0 to 0.21.0 (#217)
- *(deps)* Bump serde from 1.0.216 to 1.0.217 (#216)
- *(deps)* Bump reqwest from 0.12.9 to 0.12.11 (#215)
- *(deps-dev)* Bump eslint-plugin-react-hooks from 5.1.0-rc-fb9a90fa48-20240614 to 5.1.0 (#200)
- *(deps-dev)* Bump @vitejs/plugin-react-swc from 3.7.1 to 3.7.2 (#201)
- *(deps-dev)* Bump typescript-eslint from 8.14.0 to 8.19.0 (#214)
- *(deps)* Bump openai from 4.72.0 to 4.77.0 (#203)
- *(deps)* Bump @uiw/codemirror-themes from 4.23.6 to 4.23.7 (#199)
- *(deps-dev)* Bump husky from 9.1.6 to 9.1.7 (#227)
- *(deps-dev)* Bump eslint-plugin-unicorn from 56.0.0 to 56.0.1 (#224)
- *(deps)* Bump glob from 0.3.1 to 0.3.2 (#220)
- *(deps)* Bump axum-streams from 0.19.0 to 0.20.0 (#221)
- *(deps-dev)* Bump eslint from 9.14.0 to 9.17.0 (#225)
- *(deps-dev)* Bump @types/node from 22.10.2 to 22.10.5 (#228)
- *(deps)* Bump @radix-ui/react-switch from 1.1.1 to 1.1.2 (#226)
- *(deps)* Bump async-trait from 0.1.83 to 0.1.85 (#223)
- *(deps)* Bump reqwest from 0.12.11 to 0.12.12 (#222)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 1 directory with 20 updates (#234)
- *(deps-dev)* Bump vite from 5.4.10 to 5.4.12 in /web-app in the npm_and_yarn group across 1 directory (#286)
- *(deps)* Bump the prod-npm-minor-dependencies group with 13 updates (#278)
- *(deps)* Bump the npm_and_yarn group with 2 updates (#285)
- *(deps-dev)* Bump eslint-config-prettier from 9.1.0 to 10.0.1 in the dev-npm-major-dependencies group (#281)
- *(deps-dev)* Bump vite from 5.4.10 to 5.4.12 in /web-app in the npm_and_yarn group across 1 directory (#292)
- *(deps)* Update pnpm to version 9.15.4 in package.json files
- *(deps)* Bump openssl from 0.10.68 to 0.10.70 in the cargo group across 1 directory (#316)
- *(deps)* Bump react-router-dom from 6.28.0 to 7.1.5 in the prod-npm-major-dependencies group across 1 directory (#317)
- *(deps-dev)* Bump vite from 5.4.14 to 6.0.11 in the dev-npm-major-dependencies group (#295)
- *(deps)* Bump react-router-dom from 6.28.0 to 7.1.3 in the prod-npm-major-dependencies group (#280)
- *(deps)* Bump the prod-npm-minor-dependencies group with 9 updates (#325)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 13 updates (#326)
- Implement workflow consistency tests (#291)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group across 1 directory with 4 updates (#366)
- *(deps)* Bump @tanstack/react-query from 5.66.0 to 5.66.5 in the prod-npm-minor-dependencies group (#358)
- *(deps-dev)* Bump the dev-npm-major-dependencies group with 2 updates (#400)
- *(deps)* Bump react-markdown from 9.0.3 to 10.0.0 in the prod-npm-major-dependencies group (#399)
- *(deps-dev)* Bump the dev-npm-minor-dependencies group with 7 updates (#398)
- *(deps)* Bump the prod-npm-minor-dependencies group with 2 updates (#397)
- Deprecate onyx-public-releases and use onyx (#419)

### 🚜 Refactor

- Remove unused GitHub workflows
- Update .cargo/config.toml
- Update Rust Toolchain Target and install script
- Simplify release binary naming convention
- Remove unused GitHub workflows and update installation script
- Add changesets workflow for release.yaml
- Update .cargo/config.toml and Cargo.toml
- Update release.yaml and README.md
- Remove unused GitHub workflows and update installation script
- Update installation script URL in README.md
- Update CI workflow to include pull request types and concurrency
- Update CI workflow
- Simplify CI workflow steps for formatting and linting
- Release.yaml to improve concurrency and cancel-in-progress behavior
- Avoid using sudo
- Dont override config file if it has already existed
- Ensure that install dir work
- Simplify condition checks and improve code readability (#83)
- Shorten the binary name
- Remove deprecated python setups
- Remove create-cache workflow and update release workflow for tauri and CLI builds
- Update changelog path in release workflow
- Unify arrow version and error handling inside connector (#349)
- [**breaking**] Change naming of some primites (steps, warehouses -> tasks, databases) (#401)
- Add alias to ensure backward compatability

### 📚 Documentation

- Update readme for internal setup and instructions (#15)
- Update theme and get started documentation (#19)
- License onyx to agpl v3
- Add explanation for protoc and remove windows
- Core workflow (#30)
- Add content to Ollama and Open AI (#36)
- Doc improvements (#52)
- Edit command for quickstart
- Update instruction
- Enhance quickstart documentation and refresh brand assets (#58)
- Update readme
- Create first draft of guide on contributing to documentation
- Add docs for the different workflow types
- Update basic command list to indicate you have to be in project repo
- Update config docs to new config style
- Update installation command
- Add CLI shortcut and command references (#149)
- Update welcome documentation titles and links
- Add workstation setup guide and beginner resources
- Restructure beginner resources and add new guides
- Add pull request template
- Add pull request template
- Update pull request template to enhance test plan and checklist sections
- Refine pull request template by removing unnecessary header
- Add release guideline (#218)
- Update agents and semantic model documentation with configuration and usage examples (#303)
- Split readme into two
- Add contributing docs
- Update banner
- Optimize image
- Correct reference to onyx
- Clean up readme to have only quickstart and intro
- Fix formatting in README.md for better readability
- Reset CHANGELOG

### 🎨 Styling

- Apply auto format to code
- Apply clippy fix
- Apply fmt fix

### ⚙️ Miscellaneous Tasks

- Update README
- Misc on error message and prompt
- Hardcode db connection string
- Improve output format prompt
- Cleanup println
- Add codeowners and precommit config
- Check build, run test and lint format
- Add change detection
- Use change detection in onyx ci
- Add continuous release workflow and configuration
- Add build frontend assets
- Lock pnpm ver
- Minor improvements to ci and release workflow
- Add auto release workflow
- Replace action setup of pnpm with yaml string
- Add package json file
- Temporarily disable cross compilation
- Use latest ubuntu for better version of protoc
- Use latest ubuntu for better version of protoc
- Remove cargo build in ci because it might takes too long
- Run cargo build with warnings only
- Treat warning as warnings
- Allow build to succeed with warnings
- Demo
- Temporarily cutdown some steps for CI because it takes too long
- Add concurrency control for release step
- Relax tagging scheme so more tags can be grouped together
- Set gh token for github public release
- Adjust concurrency key
- Set github user name for a successful tag
- Use a different cache key for better hit
- Fmt
- Bump version and push tag using formal actions
- Separate public release into another workflow
- Update release event type to "published"
- Update buffered
- Format code
- Fmt
- Replace public release job
- Temporarily allow edited event to trigger build
- Allow workflow public release to run manually
- Set owner and repositories in app token
- Ignore db file
- Return is_human and created_at
- Stream question answer object
- Cargo
- Stream question first
- Anchor sql look up in data path (#59)
- Sort by updated_at
- Bump version
- Use 3rd party action for some dependencies
- Cache pnpm
- Change repo name for onyx core to onyx
- Bump version
- Fix syntax error in release dep install
- Run db migration at startup (#66)
- Add linters to commit stage
- Fix db location, reduce streaming delay (#71)
- Remove fake streaming (#74)
- Enable cargo check to run on main
- Fix missing repo token
- Bump version
- Add dist/.gitkeep
- Bump version
- Bump version
- Add more events to automatically trigger release
- Turn off windows release for now
- Bump version
- Unify release into one job
- Onyx run should just run the query (#110)
- Change all to ref_name
- Bump version
- Remove reference to example config
- Add clear cache workflow and ignore docs folder
- File relative comment
- Fmt
- Bump version
- Install script for windows
- Allow onyx fmt to run on main branch again
- Dont run on main branch
- Bump version
- Upload json schema together with onyx bin
- Add a step to override old schemas
- Bump version
- Regenerate json-schemas
- Disable windows
- Render jsonl
- Change path from schemas to json schemas
- Remove gen config schema from ci
- Update workflows
- Bump version
- Fallback to default fetching behaviour for add and commit
- Bump version
- Bump version
- Bump version
- Bump version
- Bump version
- Bump version
- Move everything to examples
- Bump version
- Add cache for json schemas generation
- Remove files that might cause dirty state
- Trigger build
- Bump ver to test release
- Remove excessive steps
- Fix path for release artifacts
- Change order of runs and unify json schemas into prep release
- Unify into release-please
- Ignore ci when running on release branch
- *(main)* Release 0.2.0 (#173)
- Enable github release for release-please
- Release please should use draft
- Add some configs for release-please
- Adjust release-please
- Add tag true
- Try to sync configuration of release please with git cliff
- Bootstrap releases for path: .
- Change config for release please action
- Ignore label autorelease when running ci
- Match release manifest with current ver
- *(main)* Release 0.1.27 (#178)
- Add release-type rust
- Update condition for CI to run when autoreleasing
- *(main)* Release 0.1.27 (#179)
- *(main)* Release 0.1.28 (#180)
- Comment out update json schemas to save bandwidth
- Release please bootstrap sha
- *(main)* Release 0.1.28 (#185)
- *(main)* Release 0.1.29 (#186)
- *(main)* Release 0.1.30
- Change release please settings
- *(main)* Release 0.1.28 (#189)
- Remove draft setting or else tags wont be published
- Add missing artifacts dir
- *(main)* Release 0.1.29 (#191)
- Allow artifacts to be merged
- Ensure releases are executable
- Support passing tag to manual release
- Support passing tag to checking out
- Make tag input required for release workflow
- Prioritize tag input over ref name in release workflow
- Update job name to clarify binary compilation in release workflow
- Add GH_TOKEN environment variable for release tag declaration
- Fix output variable name for release tag in public release workflow
- Notification for releases (#195)
- *(main)* Release 0.1.30 (#194)
- Change slack action to use env
- Move generation of config schema to another job
- Update json schemas
- Remove unused deps (#197)
- Update dependabot schedule
- Add broken link check and typo check (#276)
- Remove unused dependencies (#274)
- Update broken link check to specify root directory and add .lycheeignore
- Update CI workflow to allow scheduled runs and set dependencies for typos and links jobs
- *(main)* Release 0.1.31 (#196)
- Update release workflow to create RELEASE_NOTES file before appending release notes
- Fix syntax error in public release workflow for tagging
- Fix output variable naming in public release workflow
- Update release workflow and fix formatting in package.json
- Enhance release workflow with unique identifier and improved tag description
- Update example
- Update example
- Rename install-desktop.sh to install_desktop.sh and add cleanup logic
- Update examples
- Increase lts version for node
- Remove commit-msg hook dependency on app web
- *(main)* Release 0.1.32 (#277)
- Add GH_TOKEN environment variable to release workflow for secure access
- Update base64 dependency and add cargo-workspace plugin to release configuration
- Remove unused library configuration from Cargo.toml
- Release main (#327)
- Update CI workflows and linting configurations
- Add Tauri dependencies installation step to CI workflow
- Temporarily disable all workspace due to disk space issue
- Trigger ci
- Update cargo commands to use workspace and re-enable JSON schema check
- Comment out Ubuntu build steps in release workflow
- Add cleanup step for Tauri build to reduce cache size
- Add checkout step in release workflow to ensure full repository history
- Update release configuration to include web-app component and version bump
- Add changelog to web-app folder
- Add node workspace plugin to release please config
- Update dependencies in package.json files
- Add .taurignore file to exclude specific directories
- Remove web-app configuration from release-please config
- Remove web app version
- Bring back outer changelog
- Remove default agents config, make defaults optional (#336)
- Housekeeping the docs and run cargo clippy fix for all codes (#342)
- Update packages
- Remove unused dependencies
- Release main (#343)
- Synchronise version
- Release main (#352)
- Revert changes to release script
- Release 0.1.35
- Ignore crates onyx desktop opensource folder
- Enable oss version to run ci and hide more files
- Define pr move and ignore push move
- Retain web app dist
- Hide dist file
- Use placeholder dist file
- Remove release guideline file (#367)
- Lock libduckdb sys
- Rename onyx community to onyx core
- Release main (#365)
- Release main (#375)
- Release main (#378)
- Sync version
- Update version to 0.1.38 for onyx and onyx-py packages
- Release 0.1.38
- Remove changesets job from prepare-release workflow
- Release 0.1.38
- Enable app signing for macos  (#371)
- Resync all changelogs
- Regenerate changelogs
- Bring back old changelogs and try another config
- Release main (#379)
- Revert to old configurations of release-please
- Comment out macOS certificate import and verification steps in release workflow
- Add "web-app" to the release-please configuration
- Remove "web-app" configuration from release-please setup
- Update pull request template to use comments for guidance
- Re-enable building CLI for ubuntu
- Reenable ubuntu build
- Upgrade deps
- Update cleanup command in CI workflow to target specific files
- Update cleanup command in CI workflow to remove all debug artifacts
- Add logging for tauri desktop app + unify logging folder  (#381)
- Resync pnpm lock yaml
- Enable releasing for minor versions
- Release 0.1.39
- Add support for 0.1.x branch in CI workflows
- Clean up old branches
- Update repository reference in public release workflow
- Change eval_type to type (#411)
- *(main)* Release (#387)
- *(release)* Comment out aarch64 target in workflow
- *(main)* Release (#418)
- Resync version
- Rename workflow
- *(experiment)* Push more branch to oss
- *(experiment)* Allow direct building from opensource repo
- Release 0.1.0
- Reset version
- Increase commit search depth to 1000 in release-please config
- Add debug logging for openai > reqwest (#429)
- *(main)* Release (#427)

<!-- generated by git-cliff -->

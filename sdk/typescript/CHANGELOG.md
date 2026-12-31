# Changelog

All notable changes to the Oxy TypeScript SDK will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **`ctx.sleep(ms)` in custom-app functions** (`OxyFunctionContext.sleep`), the isolate's timer:
  it has no `setTimeout`. It never waits less than asked: a wait that would end within 250 ms of
  the run's deadline, or is longer than the function's timeout, throws instead, and `ms` must be
  a finite number, 0 or more (a `TypeError` otherwise). A cancelled or stopped run ends a pending
  sleep at once. The wait counts toward the function's timeout, not its CPU-time limit; it is not
  a host call, so it needs no capability and is not in the call trace. Optional on the type, since
  an older server has no binding. `createTestContext` (and so `oxyc fn dev`) waits for real,
  refuses what the host refuses (except the deadline, which a test has no clock for) and records
  each wait on `t.state.sleeps`; pass `sleep: async () => {}` in its options for a test that
  should not wait.
- **`ctx.fetch` returns the response headers** (`OxyFetchResult.headers`). A plain object keyed by
  lower-case name, a repeated header (`link`, `vary`) joined with `", "`; `set-cookie`, hop-by-hop
  and proxy headers, and values whose bytes are not UTF-8, are left out (UTF-8 beyond ASCII is kept). Names plus values are capped at
  16 KiB, separately from `maxResponseBytes`: a header that would pass the cap is left out whole
  and the call still succeeds. Optional, since an older server sends none. `createTestContext`
  (and so `oxyc fn dev`) applies the same rules to a fixture's `headers`, given as the upstream
  sends them (`t.state.fetch.on(url, { body, headers: { Link: [...] } })`).
- **Ready-made pipeline sources** (`@oxy-hq/sdk/sources`): `restSource`, `githubSource` and
  `slackSource`, each returning `{ resources }` to spread into `definePipelineSource`.
  `restSource({ baseUrl, auth: { env }, resources })` reads a paginated REST API through
  `ctx.fetch`, with the credential from `ctx.env` (a header, `Bearer` by default, or a query
  parameter). It pages by page number, offset, a body token or a body next-URL (a next URL on
  another origin is refused, so the credential stays with the API). An `incremental` field
  (`param`, `order: "asc" | "desc"`) makes runs read only what changed: oldest-first APIs paged by
  number or offset move the watermark every page, newest-first ones stop at the first record
  older than it, and `partitions` (one per Slack channel) start the next run from this run's
  clock; a partition appended to the list since the last run is read from `incremental.initial`.
  Delivery is at least once at the boundary. 408, 429, 500, 502, 503 and 504 throw `RetryableSourceError`, which
  the host retries; any other non-2xx, or a missing secret, stops the run without a retry. A host
  page makes up to `requestsPerPage` (4) upstream requests, stopping before `recordsPerPage`,
  before another response twice the largest so far could pass `pageBytes`, or near the deadline
  (one response must fit `pageBytes` alone); the cursor holds only a position (a page, a token, a watermark).
  `githubSource({ owner, repo })` serves airway's `github_source` resources (`issues` with pull
  requests unless `issuesIncludePulls: false`, `pull_requests`, `comments`, `commits`, `releases`,
  `tags`, `branches`, `contributors`, `stargazers`, `workflows`), `issues`, `pull_requests` and
  `comments` incremental, `commits` in full unless `incrementalCommits: true` (which misses
  commits a merge brings in with older dates), and retries a rate-limit 403. `slackSource({ channels })` serves `channels`, `users` and `messages`
  (each tagged with its `channel`, incremental by `oldest`); `ok: false` stops the run, except
  `ratelimited` and Slack's server errors, which are retried. `githubSource` pages by the `Link`
  header's `rel="next"` (a `page` strategy option, `link: true`, keeping only the page number in
  the cursor, so a page-number cursor stored earlier resumes as it is; with no `Link` header it
  stops on a short page). A 429 or 503 with a `Retry-After` the page has time for is waited out
  with `ctx.sleep` and sent once more inside the page; otherwise (no time for it, `ctx.sleep`
  refusing it, or an older server with neither `ctx.sleep` nor a timer) it throws
  `RetryableSourceError` for the host's backoff.
- **`definePipelineSource` for a pipeline source function** (`@oxy-hq/sdk/pipelines`). Give it
  one handler per resource, `(ctx, { resource, cursor, limits, deadline, timeLeft })` returning
  `{ records, cursor, hasMore }`. It reads the host's `{ resource, cursor, limits, timeoutSeconds }` request
  (the handler is told the default limits, 5,000 records / 8 MiB / 4 KiB, for any the request
  lacks), and checks the page as the host will before answering: every record a JSON object, the record count,
  the records' bytes and the cursor's bytes within the limits. A page over a limit is refused
  naming the limit (`limits.recordsPerPage`, `limits.pageBytes`, `limits.cursorBytes`). A limit
  the request does not carry is checked at the ceiling (25,000 / 16 MiB / 16 KiB), since the
  pipeline may have raised it; the host has the last word. An
  undeclared resource, a page over a limit, a record that is not an object and a thrown
  `PipelineSourceError` are answered `200 { error: { code, message } }`, which the host fails the
  page with as `source_refused_page` and does not retry, `<code>: <message>` in the pipeline's
  run record; any other throw is retried. `deadline` is the run's timeout as the host sends it
  (`timeoutSeconds`: the function's in `oxy-app.json`, or 300 s for a pipeline source that sets
  none), or the `timeoutSeconds` option when that is shorter (a whole number from 1 to 300; any
  other value throws), less a margin of a tenth, 1-30 s: a timestamp, to compare with
  `Date.now()`. Needs a host that includes oxy-hq/oxygen-internal#5594: an older one runs a pipeline
  source for 10 s unless `oxy-app.json` sets `timeoutSeconds`, and records a refusal as
  `source_page_invalid` without its message.
- **`runPipelineSource` in `@oxy-hq/sdk/testing`**, and `t.runPipelineSource(handler, options)`
  on `createTestContext`: drives a source page by page as the host does, carrying each page's
  cursor into the next call while `hasMore`, and returns the pages, the records, the cursor the
  host would store and, when a page would be refused, the host's code (`source_failed`,
  `source_refused_page`, `source_page_invalid`, `page_too_large`, `cursor_too_large`,
  `record_not_object`). It sends `timeoutSeconds` (the `timeoutSeconds` option; else, on `t`, the test
  function's `timeoutSeconds` in the manifest; else 300), and reads an answer's `error` as the host does: it wins over a page beside it,
  `null` is none, and one that is not `{ code, message }` strings is `source_page_invalid`.
  `limits: null` and `timeoutSeconds: null` send none, as an older host did, and `hostLimits`
  sets what the host enforces. The handler is called directly, not under `t.run`
  (Node's `Response.json` needs the `Buffer` that `t.run` removes); the pipelines entry is held to
  the isolate's globals by its own test.
- **Pipelines in the manifest.** `OxyAppManifest` has `pipelines` (`OxyAppPipelineManifest`:
  `source`, `resources`, and optional `sourceConfig`, `destination`, `schedule`, `timezone`,
  `limits`, `concurrency`) and a function entry has `pipelineSource`, and the JSON Schema
  carries both. `validateOxyAppManifest` (so `oxyc validate`, `oxyc publish` and the Vite
  plugin) refuses what publish refuses, in publish's words: more than 8 pipelines, a bad
  pipeline or resource name, a `builtin:` source, `sourceConfig` beside a function source, a
  destination other than `"airhouse"`, a concurrency other than `"pipeline"`, a limit outside 1
  to its ceiling, no resources, `merge` without `primaryKey`, `replace_by_parent` without a key,
  `replacing`, a source that is not a declared `"pipelineSource": true` function, a source with
  another trigger or `route: true`, and an `on: { table }` watch on an `_aw_*` table or a
  `replace` resource's table. An unknown key anywhere under `pipelines` is an error, not a
  warning. `checkPipelines` returns the same findings with publish's code.

### Changed

- **`definePipelineSource` uses the host's pipeline source contract from
  oxy-hq/oxygen-internal#5594; do not deploy a source built with it to a host without #5594.**
  `timeoutSeconds` no longer defaults to 10: leave it out and the deadline follows the
  `timeoutSeconds` the host sends (300 s for a source that sets none in `oxy-app.json`); an
  explicit value outside 1-300 throws from `definePipelineSource` instead of being clamped. A
  refusal is `200 {"error":{"code","message"}}`, no longer with the message also in a string
  `records` to make the old host's parse fail; the SDK no longer cuts the message to 185
  characters (the host keeps 300 of `<code>: <message>`).

### Fixed

- **A pipeline column's `dataType` names only the types the page loader knows.** The manifest's
  `pipelines.<p>.resources.<r>.columns.<c>.dataType` took any string, and the doc comment's example,
  `"bigint"`, made a run fail on its first page with `column_type_unknown`: the loader (Airway) spells
  it `big_int`. The type is now `OxyAppPipelineColumnType` (`text`, `double`, `bool`, `timestamp`,
  `date`, `time`, `big_int`, `binary`, `json`, `wei`), the schema has it as an enum, and
  `validateOxyAppManifest` / `checkPipelines` refuse any other name with publish's new code,
  `pipeline_column_type_unknown`, and the right name for common spellings (`` `bigint` → use
  `big_int` ``, `string` → `text`, `boolean` → `bool`, …). `PIPELINE_COLUMN_TYPES`,
  `isPipelineColumnType` and `suggestPipelineColumnType` are exported from `@oxy-hq/sdk/manifest`.
- A `pipelineSource: true` function counts as an invocation surface, and is never taken for
  HTTP-served: with `route: false` it is no longer refused for having no surface.

## [2.40.0] - 2026-12-26

### Added

- **Rooms: people in the app at the same time (preview).** `useRoom(name, { onMessage })`
  gives `members` (who is here, with the name and id of their session and the last state
  they set), `send` for a passing message, `setState` for what is true of you now, `status`
  and `ping`. `joinRoom(name, handlers)` is the same without React, for a game or a canvas.
  The connection is shared by the page, comes back by itself after a deploy and says your
  last state again. A message or a state is at most 1 KB, and nothing is stored: a record is
  still written by a function. Rooms are off unless Oxygen has turned them on for the
  organization; `status` is then `"unavailable"`, as it is in `pnpm dev`.
- **Files go with an app call.** `ctx.apps.call` and `ctx.apps.send` take `files`, keys of this
  app's storage. Each is copied into the other app's storage under `from/<this app>/`, and its
  function finds the copies in `ctx.caller.files` (`OxyHandedFile`: `key`, `name`,
  `contentType`, `size`). Both functions need `storage.read`; at most 20 files and 50 MiB go
  with one call, and a refused one copies nothing. A send copies at once, so its source may be
  deleted before the delivery. `createTestContext` refuses the same, records `files` on a send,
  and takes `caller.files`. A server older than this change ignores `files` on a call or send:
  a function that needs one should check that `ctx.caller.files` is there.
- **Concurrency groups.** `"concurrency": { "group": "model", "max": 3 }` on a function in
  `oxy-app.json` lets at most `max` queued runs of the functions naming `group` run at once
  in one app environment (a sandbox's runs never take production's places); the rest wait
  queued, oldest due first. Schedule fires, `ctx.tasks.enqueue`, events, directed sends,
  checks and Run now are counted; route calls are not. `group` is 1–64 lower-case letters,
  digits, `-` and `_`; `max` is 1–16; every function naming a group gives it the same `max`.
  `oxyc validate` and publish refuse anything else, and the JSON schema carries the field.
  A schedule picks up its function's group at the next publish.
- **`ctx.llm.complete` reads a stored PDF or picture.** `content` takes `{ type: "document",
  storageKey, title? }` (a PDF) and `{ type: "image", storageKey }` (PNG, JPEG, GIF or WebP)
  blocks beside the text ones (`LlmContentBlock`, `LlmDocumentBlock`, `LlmImageBlock`). The host
  reads the object from the app's storage silo, so its bytes never enter the function, and sends
  it to the model before the text. It needs the function's `storage.read` as well as `llm`
  (`StorageCapabilityMissing` otherwise); the bytes decide the kind, and a missing key or the
  wrong kind is `LlmBadRequest`; at most 10 blocks and 32 MiB of stored objects a call, within the provider's own bounds; a
  model that reads no PDFs (or no pictures) is `LlmAttachmentNotSupported`. `createTestContext`'s
  `llm` refuses the same. A server older than this change refuses the new blocks with
  `LlmBadRequest`.
- **`ctx.tasks.hold / release / held`.** An app environment holds its own queued work
  without losing it: while held, no queued run of the environment starts (tasks, cron
  fires, Run now, event deliveries); they wait, queued, and spend no attempt. Runs in
  flight finish, and route calls are never held. `hold({ reason?, forSeconds? })` answers
  `{ held: true, reason, since, until? }` (`reason` at most 200 characters, `forSeconds`
  60 to 604,800; without it the hold lasts until `release()`); a hold while held renews it
  and keeps `since`. `release()` answers `{ released }`; `held()` the hold or
  `{ held: false }`. A cron that fires while held leaves one run waiting. A read-only
  function cannot hold or release. Optional on `OxyTasksApi` (`OxyTaskHoldApi`): a server
  before this release binds `enqueue` only. `createTestContext` keeps the hold in
  `state.tasks.hold`.
- **`ctx.user.positions`.** The org positions the caller holds,
  `[{ id, name, scope, locationId }]`, resolved by the same read as `reach` (no extra query
  per request). `[]` for a device, a schedule, an event, a task, a webhook run and a caller
  who holds none; an absent field (an older server) reads as `[]`. `holdsPosition(ctx.user,
  name, { at? })` in `@oxy-hq/sdk/ops` tests it, and `createTestContext` takes `positions`.
- **A function's `access`.** `"access": "admin"` on a function in `oxy-app.json` refuses
  anyone who is not an app admin on the function's route with `403 FunctionAccessDenied`,
  before the isolate starts. The one value; any other fails `oxyc validate` and publish, and
  `access` beside `webhook` or `callable: true` is refused (a call from another app runs as
  the person behind it). **Rolling out in two server releases:** the first enforces a
  stored `access` and still refuses it at publish (`function_access_not_accepted_yet`), so
  no older server can serve the build ungated; the next accepts it. Until publish takes
  it, keep the `ctx.user.appRole` check in the function. Schedules and other queued runs pass (they run as
  the org owner or the system). The JSON schema carries the field.
- **Try a call as a member.** On a `dev-<handle>` sandbox, the `x-oxy-fn-as-role: member`
  header (`oxyc fn call … --app-env dev-<handle> --as member`) lowers that call's
  `ctx.user.appRole` and `access` gate to `member`. It only lowers, is refused (`403
  AsRoleNotAllowed`) on production and staging, and a value other than `member` is `400
  AsRoleInvalid`.

### Changed

- **`@oxy-hq/sdk/testing`: the storage fake gives and wants the host's keys.** `ctx.storage` in
  `createTestContext` used to return the pathname it was given (`invoices/x.csv`), so a test
  passed for code that assumed a key equals its pathname, and the host refused every call
  (`customer-app-storage/<app id>/invoices/x-ab12cd34.csv`). It now applies the host's key
  rules: `put`, `getUploadUrl` and `copy` return the full silo key (pathnames sanitized, the 8
  hex suffix with `addRandomSuffix` and on `getUploadUrl`); `get`, `head`, `getDownloadUrl`,
  `delete` and `copy`'s source refuse a short key, another app's key or a `..` segment with
  `ctx.storage: storage access denied: key '<key>' is outside this app's storage` (or
  `contains a path traversal`); `list` returns full keys, takes a short or full prefix and
  pages 100 by default (at most 1000); conflicts, a same-key copy and a missing copy source use
  the host's words. A `document` or `image` block of `ctx.llm.complete` is held to the same key
  rule, and answers `LlmBadRequest: storage access denied: …` like every other block failure
  (the host used to leave that one message unlabelled). **Migration:** hand `get`, `head`, `delete` and a block the key `put` or `getUploadUrl`
  returned, and seed `state.storage` or name an object with `t.storageKey("pathname")`, the
  full key the host gives that pathname.
- **`ctx.llm.complete` caches only the `system` prompt.** On an Anthropic model the host used
  to mark the call's `content` for the prompt cache as well, although no later call repeats
  it, so every call paid the cache-write rate (1.25x input) on its content. Now the content
  is billed at the plain input rate: `cacheWriteTokens` falls by the content's tokens and
  `inputTokens` rises by the same. The `system` prompt is cached as before: the first call,
  and the first after 5 idle minutes, writes it; the others read it (`cacheReadTokens`). A
  `system` prompt shorter than the model's minimum cacheable length is not cached at all,
  as before.

### Fixed

- **A tab strip that shares its row no longer loops between strip and select.** `DefaultTabs`
  and `Segmented` swap a strip too wide for its room to a select, and swapped back once the
  room was as wide as the strip. A strip beside a toolbar gets only part of its row, so on a
  phone that test came back true at once and the two swapped forever (React's "Maximum update
  depth exceeded"). `useStripFits` now waits until the room has grown by what the strip
  lacked (`DefaultTabs.test.tsx`, "stays a select while a row it shares is still too narrow
  for it").

## [2.39.0] - 2026-12-19

Everything since 2.38.0 on main: app function tasks (`ctx.tasks.enqueue`, `ctx.task`;
#5436, #5438, #5439), a frontline device's read of its own store through `ctx.org` (#5363),
and the fixes below.

### Added

- **`ctx.tasks.enqueue(fn, { key, delaySeconds?, ref? })` and `ctx.task`.** A function
  queues a run of one of its own app's functions, in the same environment, and returns;
  the target declares `"task": true`. A live task with the same key absorbs a repeat
  (`deduped: true`). The run reads `ctx.task` (key, ref, attempt, who queued it).
  `createTestContext` fakes it with the host's checks and records `state.tasks.queued`.
  Limits: 8 enqueues per invocation, 16 live tasks per app and environment. Every enqueue
  from a task's run waits at least 5 s (a smaller `delaySeconds` is raised, not refused);
  the answer's `delaySeconds` (`OxyTaskEnqueued`) is the delay used.

- **A frontline device's call may read `ctx.org` for its own location.** On a device's call
  (`ctx.user.kind === "device"`), `places()` answers the device's place and its ancestors and
  `assignments()` the people rostered there; `people()` is refused, and so is a device with no
  location. `OxyFunctionDevice` moved to its own module and is still exported from the same
  place. (#5363)

### Changed

- **`ctx.notify`'s `idempotencyKey` holds for 30 days.** The doc comment now says how long a
  repeat with the same key is absorbed. (#5404)

### Fixed

- **The test context's fetch rules treat `localhost.` as `localhost`.** A fully qualified host
  with a trailing dot is refused the same way the host refuses it. (#5417)

## [2.38.0] - 2026-12-15

Everything since 2.37.0 on main: an app's session tags and the `insights` block of
`oxy-app.json` for the platform's session insights (#4705), and the decision fixes below.

### Added

- **`tagSession(tags)`: tag the person's recorded session.** For an app that records
  sessions (`insights.replay`), the tags are sent with the recording, so the app's admins
  can narrow the console's session list to a store, a role or a kiosk. A tag set before
  the platform's recorder has loaded is queued in `window.oxyReplay.pending`. Without
  replay it sends nothing. `Window` gains `oxyReplay` (`OxyReplayApi`); the tags type is
  `OxySessionTags`.

- **`insights` in `oxy-app.json`, and "Send feedback" in `<OxyShell>`.** The manifest takes
  an optional `insights` block (`OxyAppInsightsManifest`): `replay`, `mask`, `block`,
  `screenParams` (the query parameters that are part of a screen, for an app that routes
  by `?module=`) and `surveys` (`OxyAppSurvey`), all off unless the app asks, and carried in the generated
  `schema/oxy-app.schema.json`. A survey marked `menu: true` is offered by the shell at the
  foot of the rail and in the phone's nav sheet, named by its `title` or "Send feedback";
  a pick asks the platform's survey widget to open it (`window.oxySurvey.open`), every
  time. `OxyInjectedAppConfig` gains `insights` (`OxyInjectedInsights`), and `Window`
  gains `oxySurvey` (`OxySurveyWidget`), so an app outside the shell can open a survey
  from its own button with types. A page whose build offers no menu survey renders the
  shell exactly as before.

- **`ctx.llm.complete(request)`: one model call on the workspace's own model.** The host makes
  the call with the org's own key, which never reaches the function, and answers with the
  `text`, the parsed `json` when a JSON Schema was given, the `model`, the `stopReason` and the
  token `usage` (`LlmCompleteRequest`, `LlmCompleteResult`, `OxyLlmApi`) (#5318). A function
  must declare `"llm": { "enabled": true }` in `oxy-app.json` (`OxyAppLlmCapability`), and one
  invocation may make at most 20 calls. A call while an Oxygen operator has paused the org's
  model calls throws `LlmSuspended` (#5369). `@oxy-hq/sdk/testing`'s context answers
  `ctx.llm.complete` from the `llm` option of `createTestContext`, gated and capped as the host
  does.
- **A frontline device can call a function.** `"devices": true` on a function in
  `oxy-app.json` lets a bound store till or tablet call its route with its own device token,
  nobody signed in (production only, for an app an org admin granted the device). Inside the
  run `ctx.user.kind` is `"device"` (`OxyIdentityKind`) and `ctx.user.device`
  (`OxyFunctionDevice`) names the device and its location (#5358).

### Changed

- **A per-entity suggestion's `score` is the suggested vector simulated.**
  `DecisionPerEntitySuggestion.score` and `metrics` come from simulating the suggested values
  together on the search's scenarios, where they were the sum of each entity's contribution.
  The sum the search ranked by is now `predicted`, and `additivity_gap` (`score` minus
  `predicted`, `null` without both values) shows when the decision's module couples entities,
  such as a budget shared across them. Both are withheld from a narrowed caller, as `score` is.

### Fixed

- **`createTestContext` refuses the `ctx.fetch` addresses the host now refuses.** The host's
  public-address check gained the shared address space `100.64.0.0/10` (what a cloud VPC and
  a tailnet hand out), `0.0.0.0/8`, `192.0.0.0/24`, `198.18.0.0/15`, `224.0.0.0/3` and IPv6
  multicast. The test context's copy of that check did not have them, so a unit test calling
  one of those addresses passed and the same call was refused in production. Both sides are
  now tested against one table of addresses (`fetch-rules.cases.txt`).

- **`@oxy-hq/sdk/decision` types match what a decision run sends.** A goal or constraint side
  that could not be computed arrives as `null`, so `DecisionScore.value` and each violation's
  `lhs`, `rhs` and `margin` (`DecisionViolation`) are `number | null`, as are a metric's `mean`
  (`DecisionMetricSummary`, candidates and the per-entity suggestion alike) and a per-entity
  row's `live` / `suggested` that no longer decodes. Added what the server already sent:
  `DecisionRun.run.span` (`DecisionRunSpan`), an input note's `regressors`, and a measured
  edge's `lift_per_unit`. These types are now checked against runs the server serializes, so a
  change to either side fails CI until the other follows.

- **`DecisionReadContext` drops `oltp` and `airhouse`.** A decision belongs to no app, so its
  loaders never had an app store open: every `ctx.oltp.query` / `ctx.airhouse.query` in
  `initialState`, `currentParameters` or `sampler` was refused at run time. It is now a type
  error. Read settings through `ctx.query` or `ctx.semantic.query`, or hand them to a run as
  `ctx.math.optimize`'s `parameters` or as stored live values (`ctx.math.setLiveParameters`).

## [2.37.0] - 2026-12-10

### Added

- **Ask Oxygen is back in `OxyShell`, behind the org's `app_shell_ask` flag.** Staff turn it on
  for one org at a time (`/admin/feature-flags`, an org override; off by default), and
  shell-context then answers `ask_enabled: true` (`ShellContextData.ask_enabled`, optional). Where
  it is on and the app binds an agent (`ask.agent` in `oxy-app.json`, shell-context's
  `default_agent`), the shell is as before 2.34.0: the top bar's Ask Oxygen button, ⌘K / Ctrl+K
  toggling the dock (`askHotkey={false}` leaves the shortcut to the app and keeps the button),
  and the Ask dock beside the app. With the flag off, the field absent (a server older than it)
  or no agent bound, the shell is exactly 2.36.0's: no button, no dock, and no key listener.
  The rail still has no Chat entry. An app gets it by upgrading to 2.37.0 and republishing; a
  flag flip then needs no republish and reaches the app on its next load (`askFlag.test.tsx`).

- **`DecisionCandidate.score.holdout` and `score.holdout_infeasible`.** An `optimize` run's
  baseline and top candidates carry their goal re-scored on the fresh holdout scenarios
  (`DecisionScore`: value and constraint violations) beside the in-sample `score`, and a top
  candidate that breaks a constraint only on the holdout is flagged. Withheld with `score`.

- **`vs_baseline[].inference.p_adjusted` on a decision run.** An `optimize` run's top
  candidates are tested against the baseline once per metric, so the raw `p_value`s overstate
  how surprising the best one is. Each tested entry now also carries its Holm-adjusted p-value
  over the whole top × metrics family (a per-entity run: over its metrics); `p_value` is
  unchanged.

- **`useFunctionQuery(name, input?, { enabled? })`: declarative, cached reads of a `readOnly`
  function.** Returns `{ data, error, isLoading, isFetching, isStale, refetch }`. Results are shared
  by function name and the input's canonical JSON, deduplicated while in flight, and
  stale-while-revalidate: a cached value is returned at once and revalidated with
  `x-oxy-fn-mode: query` and `if-none-match` (a 304 keeps the data). `refetch()` sends `?refresh`.
  A function that is not `readOnly` answers 409 `FunctionNotReadOnly`, which the hook reports as an
  error telling you to mark it. One shared `EventSource` to `__oxy/fn-events` (opened with the first
  mounted query, closed with the last) marks results stale by dependency tag and refetches the mounted
  ones; a platform without it (404) falls back to revalidating on mount and window focus, and a platform
  that does not know the read plane just answers 200, so the hook still works. A write made with
  `useFunction` that answers `x-oxy-fn-invalidated` refetches the affected queries at once. Results are
  kept in memory only, never in localStorage, IndexedDB or any other device storage. `oxyc validate`
  now checks `readOnly` / `reactive` the way publish does.
- **`readOnly` and `reactive` on a function in `oxy-app.json`.** `readOnly: true` promises the
  function only reads; publish refuses it beside a capability that writes or sends
  (`destinations`, `customerWarehouseWrites`, `secrets.write`, `email.send`, `notify`,
  `events.publish`, `storage.write`, `webhook`, `cache`). `reactive: { "maxAgeSeconds": N }`
  (default 60, at most 3600; needs `readOnly: true` and a route) lets a page reuse the result
  until data it read changes. The schema and `OxyAppReactiveManifest` carry both; nothing
  reads them yet, so a function behaves the same with or without them.
- **`useQuery` and `useSemanticQuery` take their first-screen data from the page when the platform
  fetched it.** If the runtime script left `window.__OXY_BOOT__` (`{ v: 1, get(id), done }`), a hook
  asks it for its query before fetching and uses a 2xx answer (checked like any read, shared by
  every hook with the same query); a non-2xx answer, a rejection or no entry fetches as before. A
  boot answer is used once: `refetch` and later changes fetch. Without `__OXY_BOOT__`, nothing
  changes. The queries hooks start in the first 3 s are recorded (text and params, at most 12, never
  rows) in `localStorage["oxy-boot:<project>:<pathname>"]` for the next load, and
  `performance.mark("oxy-data-ready")` fires when they have settled. Exported
  `semanticQueryKey(projectId, body)` names a semantic query.

### Changed

- **A decision run's top candidate that breaks a constraint only on the holdout is demoted.**
  It is listed with role `infeasible` (its `score.feasible` stays `true`; `score.holdout` says
  why), so `top` and the suggestion are the holdout-feasible candidates only.

## [2.36.0] - 2026-12-03

Everything since 2.35.0 on main, including the 2.35.1 fix below (many apps open at once no longer
flicker between light and dark).

### Added

- **`@oxy-hq/sdk/decision`: what a decision module is written against.** A
  `functions/<name>.decision.ts` module exports `initialState`, `currentParameters`, `sampler`,
  `policy` and `businessLogic`; this entry carries their types, `DecisionRowError`, and the
  runs a function starts and reads through `ctx.math` (evaluate, optimize, backtest; the
  function context's `OxyMathApi`) (#4039). Types only: the module runs in Oxygen's decision
  isolate. `@oxy-hq/sdk/testing`'s context answers `ctx.math` against `TestState.decisions`,
  gated as the host gates it.
- **`checks.screens` in `oxy-app.json`: the screens an app declares for the promote checks.**
  The manifest takes an optional `checks` block with one optional field, `screens`: the app's
  screens as paths relative to its root (`"checks": { "screens": ["", "stores",
  "reorder/plans"] }`, `""` the root), for the checks that open every screen of a build. An
  entry may carry a query, for an app that picks its screen by one (`"?module=waste"`,
  `"stores?tab=open"`). It has no leading slash, hash, `..` in its path or scheme, its query
  is neither empty nor spaced, and it is at most 256 characters; the
  list holds at most 30 entries, each once. `OxyAppManifest` gains `checks`
  (`OxyAppChecksManifest`), the generated `schema/oxy-app.schema.json` carries the rule
  (`items.pattern`, `items.maxLength`, `maxItems`, `uniqueItems`), and
  `validateOxyAppManifest` refuses each bad shape as an error that names the entry
  (`checks.screens.1`), so `oxyc validate`, `oxyc publish`, the Vite plugin and the SDK's
  loader all do. `@oxy-hq/sdk/manifest` exports the rule: `isValidScreenPath`,
  `SCREEN_PATH_PATTERN`, `SCREEN_PATH_MAX_LEN`, `SCREEN_PATH_RULE`, `SCREENS_MAX`; and
  `ManifestSchemaNode` gains `maxItems` and `uniqueItems`, which the validator now walks. A
  manifest without `checks` validates as before. An SDK from before this release reads
  `checks` as an unknown field: a warning, not a refusal.
- **`checkThemeCss(sources, { built: true })`, and `@oxy-hq/sdk/theme-guard`.** The theme
  guard can read an app's built CSS (Vite + Tailwind v4 output, minified, with the SDK's own
  stylesheets bundled in) as well as its source. With `built`, four readings are added: a rule
  inside `@layer theme` reads as inside `@theme`; so does an unlayered rule whose selector is
  exactly `:root, :host`, where Tailwind writes its compiled `@theme` when
  `@oxy-hq/sdk/tailwind.css` is imported before `tailwindcss`; a rule that is one of the SDK's
  own is skipped (its selector, and each declaration the SDK makes there); and selectors are
  read with their CSS escapes, so `.dark\:bg-card` is no `.dark` and a `dark:` utility's
  `:is(.dark *)` is allowed. Same rule ids and messages; an app's own `@theme` alias, allowed
  as source, is not reported once built. Without `built` the guard reads as before.
  `@oxy-hq/sdk/theme-guard` is a
  Node-only entry with the guard alone (`checkThemeCss`, `formatThemeFindings`,
  `SDK_THEME_NAMES` and their types): `oxyc` runs it for the platform's design-system check,
  which replaces the server's Rust copy of the guard. `@oxy-hq/sdk/testing` still exports it.

### Fixed

- **The rail inside an app shows two letters for an app with no icon, as Oxygen's does.**
  `OxyShell` drew the first letter of the app's name ("C" for Catering Orders) where Oxygen's
  own rail and app cards draw the first letters of its first two words ("CO"). The rail and the
  nav sheet now take `railMonogram` (`shell/railMonogram.ts`), the same rule as Oxygen's
  `AppMark`. An app with an icon looks as before.
- **`OxyAnswer` counts a SQL artifact's hidden rows from `rowCount`.** `artifacts[].results.rows`
  is a preview: a react run sends the first 10 rows of a result, with `rowCount` the full
  count. The "+N more rows" note counted the preview, so a 30-row result sent as 10 rows showed
  no note at all; it now reads "+20 more rows" (`oxyAnswer.artifacts.test.tsx`). A preview that
  holds the whole result renders as before.
- **`createRouter`'s `useRoute` re-renders when only the query changes.** It followed the path
  alone, so `navigate(route, { search })` or a `Link` with `search` that kept the path
  (`reports?range=week` to `?range=month`) changed the URL and left the screen as it was. The
  path and the query re-render it now; a change of the hash alone still does not.
- **`Sparkline shape="bars"` keeps every bar inside its box.** Each bar was centred on a line's
  point, and the points run out to the 2px pad, so the first and last bars spilled over the
  edges (three bars, `fluid` in a 600px panel: 57.6px past each). Bars now take equal steps of
  the width, the end mark on the last; lines and areas draw exactly as before.
- **The `.cjs` entries are CommonJS again.** tsdown's declaration pass wrote its ESM over every
  `.cjs` entry (2.35.0 shipped that way), so `require("@oxy-hq/sdk")` and every other
  `require` threw "Cannot use import statement outside a module". `tsdown.config.ts` drops that
  pass's JavaScript, and `pnpm build` now ends with `scripts/check-dist.mjs`, which fails the
  build unless every `.cjs` compiles as CommonJS and every entry loads by `require` and `import`.

## [2.35.1] - 2026-12-02

Released from `sdk/v2.35.0` with this one fix (branch `sdk-2-35-1`), so an app moves to it with
no other change. The Unreleased entries above are not in it.

### Fixed

- **Many apps open at once no longer flicker between light and dark.** Every app served by path
  from one host (`/customer-apps/<org>/<app>/`) shares one copy of the person's mode
  (`localStorage["oxy-person-mode"]`), and `OxyShell` wrote that copy each time its mode
  changed: on load, the mode it had just read there, and on another tab's write, the value that
  write carried. A tab echoing a value another tab had already replaced sent the two values round
  the open tabs for good, each flipping light and dark many times a second (Poke House, fifteen
  apps opened together after the mode was changed in Oxygen). The shell now writes the copy only
  with a mode it was told, the server's answer or the person's own choice; a mode read from the
  copy is shown and never written back, and on another tab's write it shows the copy as it is
  now rather than the value the event carried (`mode.test.tsx`, "the other tabs of this
  origin"). One tab looks as before; a pinned screen still leaves the copy alone.

## [2.35.0] - 2026-11-24

### Added

- **`ParentTabs` passes `data-*` attributes through to its root `<nav>`**, in every placement
  (`inline`, `page`, and `topbar`, whose `TopBarTabs` takes them too). Store Ops marks its strip
  `data-testid="parent-tabs"` for its e2e and layout walks and `data-tour` for its guided tour;
  the SDK strip dropped both, so the app kept its own copy (decision 101). The strip's own
  `data-placement` is not overridden, and props that are not `data-*` are not forwarded. A
  strip given no `data-*` renders exactly as on 2.34.0 (`ParentTabs.test.tsx`, "passes data-*
  attributes to its nav").
- **`Panel` passes `data-*` attributes through to its root** (the `div`, `section` or `aside`
  it is drawn as). Store Ops' Waste catalog panel carries the guided tour's
  `data-tour="waste-catalog"` marker, which the SDK Panel dropped, so the app could not take it
  there. Props that are not `data-*` are still not forwarded, and a panel given none renders
  exactly as on 2.34.0 (`Panel.test.tsx`, "puts the data-* props it is given on its root").

## [2.34.0] - 2026-11-23

### Changed

**The shell inside an app looks like Oxygen's own chrome** (oxygen-internal#4385, where
Oxygen's home, rail and top bar took the reference design):

- **No Chat entry and no Ask.** The rail is Home, then the apps. The top bar has no Ask Oxygen
  button, ⌘K / Ctrl+K no longer opens anything, and `OxyShell` mounts no Ask dock, even for an
  app whose manifest binds an agent. The shortcut is the app's to use. `askHotkey` is still
  accepted and does nothing. `AskDock` is still exported for an app that mounts its own.
- **Each app is drawn as its mark in the rail's grey**, cut out of its manifest icon
  (`railGlyph.ts`, the one cutter Oxygen's web-app copies byte for byte): a tile the icon sits
  on, opaque or translucent, is keyed out with any frame. The current app's mark is darker. An
  icon that cannot be cut shows the app's letter. The apps are listed A to Z.
- **Rows are Oxygen's**: grey (`--subtle-foreground`) until hovered, `--row-hover` on hover,
  `--row-selected` and medium weight for the current one, no outline and no 0.6 fade, in the
  rail and the phone's nav sheet alike. `--rail-item-active-bg` / `-fg` still override.
- Home is "Home" (was "HQ"), with Phosphor's House, as Oxygen's rail.
- **The head and foot are Oxygen's too**: the toggle is Phosphor's SidebarSimple (open or
  closed), the head is a 32px row 8px from the top with no rule under it, the open rail titles
  the apps "Apps" (`ShellRail`'s new `groupTitles`), and the open rail draws the mode switch as
  the nav sheet's "Appearance" row (desk-sized options), where Oxygen's rail draws the account
  row. `ShellRail`'s `bottom` may be a function of whether the rail is open.
  The org's logo in the head is 28px, as in Oxygen's rail (it filled the 32px cell).
- **An app's mark is drawn the size the design draws a glyph**: cut from the design's app mark,
  it keeps the glyph's own box (the middle 56% of the tile) and fills its 20px cell; cut from an
  icon on nothing, it gets a Phosphor glyph's margin. It was cropped tight and drawn at 80%.

## [2.33.0] - 2026-11-23

### Changed

**The rail opens and closes from its toggle, and the app makes room** (the web-app's rail
changed the same way in the same release). `OxyShell`'s rail, and a `ShellRail` an app draws
itself, behave like ChatGPT's and Gemini's sidebars and the reference app's Home rail:

- Closed, it is the same 48px of marks, each named in a hint. The head's one cell is the
  workspace mark, and it is the toggle: while the pointer is on the rail, or the toggle has
  keyboard focus, the mark shows the sidebar icon (`Expand sidebar`). Hovering opens nothing.
- Open, it is 14rem: each entry's name beside its mark, and a head of mark · org name · close
  toggle (`Collapse sidebar`). The rail is a flex item of the frame, so **the app's content
  column narrows by 176px** while it is open, rather than being drawn over. A screen laid out
  for a fixed width should let its column shrink (`min-width: 0`), as the shell's own column does.
- The width eases (`--oxy-duration-base` opening, `--oxy-duration-fast` closing), and not under
  reduced motion. Keyboard focus stays on the toggle as it opens and closes.
- The state is remembered per browser under `localStorage["oxy.shell-rail.expanded"]`, the key
  the web-app's rail uses, so on Oxygen's own origin (`/customer-apps/…`) the rail stays as the
  person left it between Oxygen and its apps. Blocked storage starts it closed; it still toggles.
- `ShellRail` takes an optional `title` (the name in the open head; `OxyShell` passes the org's)
  and always draws its head now, holding the toggle alone when there is no `top`. The rail is
  `role="navigation"` (`aria-label="Oxygen"`), still a `div`, so an app's `nav` rules miss it.
- `WorkspaceTile` drops its native `title`: the name is beside it when the rail is open, and
  closed it sits inside the toggle, whose hint the native tooltip would have covered.

Below 768px, and on a phone on its side, nothing changes. The nav sheet still replaces the rail,
and where an app keeps the rail there (`hideTopBar`, or a `ShellRail` it draws itself) it is the
2.32 rail: closed, no toggle, the mark plain branding, since 14rem open would leave a 375px phone
about 150px. The remembered choice is the desk's and is left as it is; the rail opens again as it
was left once the window is desk-wide (`NAV_SHEET_QUERY` stops matching).

An app gets this by moving to 2.33.0 and publishing again; a published bundle keeps the rail it
was built with.

## [2.32.0] - 2026-11-22

### Added

The pieces the apps kept local after 2.31.1, chosen from pictures (decision 99). Each is opt-in:
an app that passes none of the new props renders exactly as on 2.31.1
(`src/ui/keptPieces.defaults.test.tsx` holds the 2.31.1 markup of every one, desk and phone).

- **`PanelTable` `phoneCard` and `rowProps`** (Quadrogen's `PhoneRows` and its per-row hooks).
  - `phoneCard={{ title, aside, subtitle, figures }}`: on a phone layout each row is a card
    instead of a table row. The card is the tile (`--field` fill, `--border-subtle` edge,
    `--radius-surface`) at `paddingSm`; the title column first, the `aside` column (a status)
    at the title line's right end with the chevron after it, on the title's baseline; the
    `subtitle` on its own line; then the figures, label over value in the dim ink, as many to a
    line as fit at 5.5rem, with no cap. A column's new `phoneWide` takes the card's whole width
    (a sentence-long value). A row that opens (`onRowOpen`, or `rowProps().onClick`) is pressed
    anywhere on the card; its title is the button the keyboard reaches (`aria-current` when
    `isSelected`). `actions` sit at the card's foot; a card draws no totals row or sub-rows.
  - `rowProps={(row) => ({ ... })}`: `data-*`, `title`, `tabIndex`, key and click handlers on
    the desk row, after the table's own; its `className` joins `rowClassName`; its `onClick` is
    the row's when the table does not open rows itself. On a card the `data-*`, `aria-*`,
    `className` and `onClick` go on the card; `title`, `tabIndex` and `onKeyDown` stay desk-only.
  - Types `PanelPhoneCard` and `PanelRowProps`.
- **`Subnav` `showHeadings` and `header`** (Quadrogen's lab names and plant line): each
  section's heading printed over its links, and a line at the column's head, both in the
  eyebrow, inset to the links' 10px, at the SDK's 220px column and 36px rows. The printed
  heading is `aria-hidden` (the group already has the name); the header is the desk column's
  only (not in the sideways row below 768px).
- **Figure grids on a phone.** `StatGrid` `phonePairs`: on a phone layout two tiles to a row
  whatever `min` is, an odd last tile across the row (a tile wrapped in its hint too).
  `PhoneKpiStrip` `oddLastAcross` (`@oxy-hq/sdk/shell`): upright, an odd last tile across the
  row (Site Scout's KPI row). Both opt-in, because callers with an odd count exist.
- **`AlertStrip` `hint` and the `check` tone** (bmg reorder-sheet's attention row). `hint` puts
  the alert in the SDK's `HoverHint`, opened on hover and on keyboard focus; a plain callout with
  a hint becomes a Tab stop. `tone: "check"` ("look at this before acting") draws the new check
  status. `AlertStripTone` is `StatusTone | "check"`; `StatusTone` itself is unchanged, so a
  caller's `Record<StatusTone, ...>` still type-checks.
- **Theme: the check status**, `--status-check`, `--status-check-bg`, `--status-check-line`
  (and `--color-status-check*` in `tailwind.css`), beside the other status tones. Light: the
  chart purple `#7e22ce`, tint at 0.12, edge at 0.3. Dark: the ink `#c084fc` (the chart purple
  `#a855f7` holds only 3.78:1 on its own tint on the card), tint and edge from `#a855f7` at 0.14
  and 0.32. Five new contrast obligations: the word plain and on its tint on the canvas and a
  card (light 6.47 / 6.98 / 5.32 / 5.72, dark 7.49 / 6.59 / 6.62 / 5.65), and the body ink on
  the tint (14.52 light, 12.75 dark). The web-app's copy and the mobile token files are
  regenerated.
- **`Sparkline` `domain`, `band`, `reference`, `baseline` and `endTone`** (Accounts Insight's
  shared scale, four-week mean, cell foot and direction dot; Warehouse Management's safe
  temperature band). `domain` fixes the y scale; `band={[low, high]}` shades a range with dashed
  edges and `reference` draws a dashed line at a value, both in the neutral comparison grey
  (`--trend-peer`); `reference={{ value, from }}` starts the line at a point (half a step before
  it); `baseline` rules the scale's floor; `endTone` colours the end mark by a status's series
  colour, apart from the line's. Type `SparkReference`.

## [2.31.1] - 2026-11-21

### Fixed

- **A `Stat`'s `tip` taps on a phone with no frame from the app.** The tip took the phone kit's
  tap ⓘ after the label only where the app wrapped its phone layout in `TapHintFrame` (Poke
  House Bookkeeping alone); every other app's phone drew the desk ⓘ, and a tap on it closed the
  hint rather than opening it. `OxyShell` now provides the frame on a phone layout
  (`usePhoneLayout()`), so every app inside the shell gets the tap form. An app's own frame,
  inside the shell or around it, still wins; the desk is unchanged, a touch tablet's or a
  kiosk's desk layout included; a server render draws the desk. On a phone, `useTippedMin`
  now widens a tipped tile's `min` by the ⓘ in these apps too.
- **A `TrendChart` y-axis never prints the same label twice.** Its three gridlines are labelled
  in whole percents (a rating: tenths), so a scale under two of those steps printed one label
  twice ("24%", "25%", "25%"). Where two would match, all three take the readout's decimal
  ("24.2%", "24.8%", "25.4%"), and a percent chart's plot starts 12 units further in to make
  room for them; a scale under 0.4 points (0.04 stars) is widened to that around its middle,
  from zero for data that is not below it. A chart whose labels already differed draws exactly
  as before.
- **`checkSdkUiCopies` no longer reports a local that only holds a component**
  (`const Glyph = app.glyph`, `const Icon = Icons[kind]`), exported or not. It reports
  definitions only: function and class declarations, a binding whose value is a function or
  class expression, an arrow, `forwardRef(...)` or `memo(...)`, and exports of those. A binding
  of a value that is no component (`const Chip = 1`) is no longer reported either.

## [2.31.0] - 2026-11-20

### Added

- **The desk UI gaps the apps met moving onto 2.30.0**, so their local copies can go. Each is
  opt-in unless Changed below says otherwise: a piece that passes none of it is drawn as before.
  - `Panel`: `header`, an optional `title`, `headingLevel`, `as` (`section` / `aside`) with
    `label`, a fold (`foldable`, `defaultOpen`, `open`, `onOpenChange`, `right` as a function of
    the fold), `density="compact"` and `bodyClassName`.
  - `Sparkline`: `width` / `height`, `fluid`, one series (`peerPct` optional, `SparkPoint`,
    `sparkPoints`), `area`, `color`, `x` (points placed by a key), and `readout` (a Tab stop whose
    readings, by the arrow keys, Home / End or the pointer, show in a tooltip).
  - `StatusDot` `wordHidden`: the dot alone where the words beside it say the state; the word
    stays for assistive tech and as the hover title.
  - `DefaultTabs`: `disabled` options (passed over by the arrows, no click, focus kept),
    `stretch`, a `hint` per tab, node labels with `text` for the select.
  - `topBarFrom` `sm` (640px), `lg` (1024px) and `2xl` (1440px) for `ParentTabs` and
    `TopBarTabs`.
  - `HoverHint` `focusable`; `Stat` `tipMark` (a keyboard-reachable ⓘ on a desk, on by default
    for a tile with a `tip`: see Changed) and `valueAt`; `Stat` and `StatGrid` take the div's
    own props; `SidePanel` `id`.
  - `MetricCell` `quiet` step (decision 93): the warning tint and ink at weight 400, a quieter
    warning beside `warning` (600), `error`, `notable` and `clear`, with a `quiet` threshold
    between `notable` and `warning`. Two warning tiers map onto it: Watchlist's notable ->
    `quiet`, elevated -> `warning`, severe -> `error`.
  - `useModalFocus(ref, open, { auto: true })` for a dialog an app draws itself.
  - `TryAgainButton`; Try again carries `data-oxy-try-again`. `LoadingBar`'s `progress` defaults
    to one read. `Button` keeps a caller's `aria-busy`. `InfoIcon`.
  - `useOxyMode()` and `readOxyMode()` in `@oxy-hq/sdk/shell`: the light/dark mode in force.
  - tailwind.css: `--color-sidebar`, `--color-sidebar-border`, `--color-card-foreground`,
    `--color-status-neutral-series`, `--color-status-info-series`.
- **`checkSdkUiCopies(srcDir)` in `@oxy-hq/sdk/testing`.** The no-copy guard for an app's
  tests: it reports every component in `src/` named like an `@oxy-hq/sdk/ui` piece, with its
  `file:line`, the SDK import to use and the allow-list line
  (`// oxy-ui-local: <Name> -- <why>`; a line without a reason is a finding too). Its names
  (`SDK_UI_PIECES`) are the ui entry's own components.

### Changed

- **Visible for every app that passes a `Stat` a `tip`: the desk shows its ⓘ by default**
  (decision 89). The focusable mark sits 8px after the figure, named "About <label>", and
  focusing it opens the tip, so a keyboard reaches every source; before, the tip was a hover over
  the tile only. `tipMark={false}` keeps the hover alone. A tile without a tip, and the phone's
  ⓘ after the label, are unchanged.
- **Visible for every app with a `TrendChart`: its labels hold 12px on screen at every width**
  (decision 92, the type scale's xs step). They were xs in viewBox units, so they grew with the
  drawn width (about 14.9px in a 694px dialog). The chart now measures its drawn width (a
  `ResizeObserver`; with no layout, a server render or jsdom, it takes its viewBox's size), and
  thins the month labels by it, so a wide chart may label different months. The 560 x 178
  geometry holds at 560px and wider; a desk chart drawn narrower now draws 1:1 (its viewBox the
  drawn width, 178px tall), as `fluid` does, since the scaled 560 left no room there for a 12px
  "Comparable" or y label.
- **The failed-read message is 13px at either size** (decision 85). `LoadError`'s default
  message was 12px and only `size="lg"` drew 13px: every app on the default size sees its
  failed-read callouts a step larger; drop any override of the message's size.
- **A `Chip` with neither `tone` nor `color` is `neutral`** (the muted tint and dim ink) where it
  was the bare tag. A chip given a `color` keeps no tone.
- **Tab counts print grouped**: `12,345`, in the strip and in the select it becomes.
- **A focus trap skips what a closed `<details>` hides**, its summary kept, so Tab wraps from the
  real last control.
- **The inset ring's forced-colours outline is drawn inside** (inset ring, segments, top-bar
  tabs), where a clipping container no longer cuts it; the outside ring's is unchanged.
- **`Field` wires only a labelable control** (`input`, `select`, `textarea`, `button`, `meter`,
  `output`, `progress`); a wrapper around one is left as it is.
- **A `ConfirmDialog` body's own children lose their margins**, so its gap is the only space
  between them in an app with no reset.
- A segment that says `aria-disabled` no longer changes on hover, as a disabled button already
  did (decision 66).

## [2.30.0] - 2026-11-20

### Added

- **`@oxy-hq/sdk/ui` and `@oxy-hq/sdk/ui.css`: the desk UI every app used to copy.** The
  reference app's gallery, built once: its 25 components (Button, DefaultTabs, ParentTabs,
  Stat, Chip, StatusDot, AlertStrip, AppMark, PanelTable, DataSheet, SortHeader, MetricCell,
  Sparkline, TrendChart, Panel, Modal, SidePanel, HoverHint, Field, SelectWithOther,
  AttachmentsField, ToggleChip, StringListEditor, Loading, LoadError), its 7 patterns as
  layouts with slots (ReorderSheet, MapSidebar, MapDetailCard, FlagRow, ReviewList,
  CoverageRebalanceList, FacilityActivityFeed), its `ui.ts` recipes as the `ui` object of
  `.oxy-ui-*` classes, and the pieces three or more apps carried that the gallery lacked
  (Segmented, TableScroll, LinkList, ConfirmDialog, ConfirmInline, CountBadge, AsOf,
  EmptyState, ErrorBoundary, SearchField, CopyButton, `downloadCsv`, Subnav, TopBarLeft, a
  router and URL state, `useRetryFocus`, `useReread`, scroll focus). Each piece starts from the
  best copy in the apps, not always the reference's: the side panel is the modal `<dialog>`
  over the whole window (decision 40b), Try again never drops focus to the page, tabs give way
  to a select when they do not fit, and TrendChart's month labels never collide. Plain CSS in
  `@layer oxy-ui`, reading only `theme.css` tokens; no Tailwind and no new dependency. Nothing
  changes for an app until it imports the entry.
- **`@oxy-hq/sdk/tailwind.css`.** Tailwind 4 `@theme` names (`--color-*`, `--text-*`, the
  radius steps, `--font-sans`, `--font-mono`) mapped onto `theme.css`, with the layer order
  that puts the SDK under Tailwind's utilities. Import it before `@import "tailwindcss"`.
- **`@oxy-hq/sdk/format`.** Money, percent, number, date, relative-time, plural and list words
  and CSV, one rule each where the apps' copies disagreed. Runs in a Function as well as a
  browser. With no `timeZone`, an instant shows in the viewer's zone in a browser and in UTC
  in a Function; calendar dates are never shifted. `formatAge` moves here (unchanged).
- **`checkThemeCss()` in `@oxy-hq/sdk/testing`.** One guard for an app's tests: it fails on a
  rule that restates an SDK token, a literal colour in `@theme`, a bare `.dark` / `.light`, or
  the app's own `color-scheme` or mode block.
- **`useKeptState` and `PhoneOptionSheet` in `@oxy-hq/sdk/shell`.** State kept across the
  phone and desk swap, and a full-screen choose-one sheet for the phone kit.
- **Theme tokens:** the type scale, desk sizes (control and table padding, measures), the
  radius steps, `--app-mark-ground` / `--app-mark-ink`, and `--status-info-series`.
- **44px controls and 16px fields under a coarse pointer** for every ui piece, honouring
  `data-oxy-touch-targets="off"`.

### Changed

- **Status colours pass contrast on a selected row.** Light `--status-success-series`
  `#159946` and `--status-warning-series` `#b27a04` (was 2.69:1 on `--row-selected`, now
  3.02:1); light `--chart-cat-5` follows the success series. Dark `--status-info` is its own
  token, `#93a2ff` (the info chip's text: 3.99:1 to 4.52:1), so `--link` keeps `#8696ff`. The
  chart's info line reads the new `--status-info-series` (dark `#4f67ff`), not `--brand`.

## [2.29.1] - 2026-11-18

### Changed

- **The phone nav sheet's appearance control is one footer row.** With `theme.css`, the
  Light / Dark / System control at the bottom of the nav sheet is now "Appearance" in the
  muted ink on the left and a compact switch of three icon-only buttons (sun, moon, monitor)
  on the right, on a quiet `--accent` track with no outer edge, under a `--border-subtle`
  hairline. The selected button takes the secondary button's fill (`--btn-surface`) and full
  ink; the others are muted ink, `--btn-surface-hover` on hover. Each button is 44px wide and
  40px tall inside a 44px tap area. The group is labelled by "Appearance"; each button has an
  `aria-label` and `aria-pressed` (it was a `radiogroup` of `radio`s with visible words).
  The modes, the stored choice, the sync with the person's Oxygen setting and the rail's
  switch are unchanged. Without `theme.css` there is no switch, as before.

## [2.29.0] - 2026-11-12

### Added

- **One light/dark mode per person, shared with Oxygen.** With `theme.css` imported,
  `OxyShell` applies the signed-in person's mode from the shell context's new `mode`
  field (`null` until they choose: light), keeps this origin's copy for the pre-paint
  (`OXY_THEME_PREPAINT`, an inline script anywhere in `<head>`, now applies it before first
  paint; it settles theme-color, a later pin and `__OXY_APP__` just before the first frame,
  and takes the mode back off if `theme.css` never applied), re-reads it when the tab is
  shown again, and follows the device under `system`. A Light / Dark / System switch at
  the bottom of the rail (and of the nav sheet on a phone) writes it back, so Oxygen and
  the person's other apps follow. `<html data-oxy-mode-pin="light">`,
  `<OxyShell modePin>` and `useOxyModePin` pin a mode and hide the switch; while a pin is in
  force the shell leaves this origin's copy alone, so a pinned shared screen keeps nobody's
  mode for the next load. Without
  `theme.css`, on a server without the field, and for a crew sign-in, none of it acts.
  New in `@oxy-hq/sdk/theme`: `OxyModeChoice`, `OXY_MODE_PIN_ATTRIBUTE`,
  `OXY_PERSON_MODE_KEY`, `applyOxyMode`, `isOxyThemeApplied`, `isOxyModeChoice`,
  `resolveOxyMode`, `readOxyModePin`, `readOxyPersonMode`, `rememberOxyPersonMode`,
  `readOxyPreviewMode`.
- **44px tap areas on the shell's own chrome on a touch screen.** With `theme.css`, under
  `pointer: coarse`, the rail's entries, the Today clock, the Ask button and the update pill
  answer a tap within 44px (an invisible `::before`; nothing drawn grows; in the phone layout's
  top bar too, where the bar's own centred box no longer pulls the area off the clock), the rail's entries
  sit 44px apart so each owns its area, and the mode menu's rows are 44px. `<OxyShell touchTargets={false}>`, `useOxyTouchTargets(false)` and
  `<html data-oxy-touch-targets="off">` turn them off for an enrolled store tablet. Without the
  theme or on a fine pointer, nothing changes.
- **Staging and sandbox previews never change the person's real mode.** On a staging or
  sandbox host the switch keeps a choice in that origin's copy and never sends it (the server
  refuses the write there too); it does not snap back on a re-read or a reload.
- **`<meta name="theme-color">` follows the mode.** With `theme.css`, the shell and
  `OXY_THEME_PREPAINT` set every theme-color meta (adding one where there is none) to
  `--background` in the mode in force, pins included, and follow any later change of
  `.dark` or `data-oxy-mode` on `<html>`. New: `syncOxyThemeColor`.
- **The reference's names an app copied in by hand.** `--status-info`, `--status-info-bg`,
  `--status-info-line`, `--shadow-elevated`, `--select-chevron` and `--dot-*-glow`, in both
  modes, at the reference's values (light glows follow the corrected light dots).
- **`--chart-1` … `--chart-5` are the reference's sequential blue ramp** (`--chart-seq-1…5`),
  as its own are; categorical series take `--chart-cat-*`.
- **The breadcrumb's home link honours `data-oxy-touch-targets="off"`**, at its drawn size on
  a store tablet as the other touch rules are.
- **A `PhoneRow` in a `PhoneSheet` keeps its whole height** with the theme, under a
  `display: contents` wrapper too.
- **`PhoneKpi.tone` takes `warn`.** With the theme it is the warning status ink
  (`--status-warning`), as the desk draws it; without the prop the delta stays neutral.
- **Overlays blur the page behind them.** With `theme.css`, a design-system rule beyond the
  reference (whose dialogs only dim): a new token, `--scrim-blur` (8px), and two rules in
  `@layer theme`. Every native modal `<dialog>`'s `::backdrop` blurs by it and keeps the
  app's own scrim colour; the class `oxy-scrim` gives any other scrim (a fixed div, a Radix
  overlay) `--scrim` and the blur. The shell's nav drawer (the phone menu) dims by `--scrim`
  and blurs too. Dark `--scrim` is black at 0.5 (light keeps the reference's 0.35), so the
  blurred page still reads through it. Under `prefers-reduced-transparency: reduce` the blur
  is 0px and the scrim stays. Without `theme.css`, nothing changes: the drawer keeps 2.28's
  black at 0.8 and no blur.
- **The top bar's Ask Oxygen is the reference's secondary button**, like the app buttons
  beside it (`btnCompactSecondary`): with the theme it is filled `--btn-surface` on its
  `--border-subtle` edge in full ink, hover and open move the fill to `--btn-surface-hover`,
  and the ⌘K hint is a `--muted` chip in the muted ink. Its size, icon, hint and 44px touch
  reach are unchanged; without the theme it is 2.28's outlined button.

- **`@oxy-hq/sdk/theme.css`: the reference app's design, applied by importing it.** The
  design standard for every custom app is the oxygen reference app
  (`oxy-hq/reference-app`). `theme.css` carries its values as the theme contract's
  custom properties, each primitive citing its source line: surfaces and ink tiers,
  the frame line apart from the 3:1 control line, one brand blue, the status family,
  square corners, the system face first, 32px desk and 44px touch controls, the 1.5px
  focus ring, one elevation. Light on `<html>`, dark under `.dark` or
  `data-oxy-mode="dark"`. Every selector sits in `:where()`, so an app's own token
  declarations still win; adopting the theme means importing it and deleting them.
  The old names it maps onto the theme (`--radius`, `--font-inter`, `--ring`,
  `--color-border`, `--chart-1…5`, …) sit in `@layer theme`, so an app's Tailwind
  `@theme` keeps them too.
  Three reference values that miss a contrast obligation are corrected in the theme,
  with a comment each (dark `--brand`, dark `--disabled-foreground`, light
  `--status-warning-series`).
- **The shell and the phone kit read the theme.** Corners from `--radius-control`,
  `--radius-surface`, `--radius-overlay`, `--radius-pill`, `--button-radius`,
  `--card-radius`, `--input-radius` and `--badge-radius`; the rail, top bar, tab bar,
  sheets, cards and KPI tiles edged with `--rail-border`, `--topbar-border` and
  `--card-border`; the Ask button and the kit's chips, segments and secondary buttons
  with `--button-secondary-border` (fields keep `--border`); the rail and bars on `--rail-bg` and
  `--topbar-bg`; touch targets from `--control-h-lg`. Each is read as
  `var(--theme-name, <what 2.28 drew>)`, so an app that does not import the theme
  renders as before, its own `--radius`, `--border` and `--oxy-shell-*` overrides
  included.
- **With the theme, the shell's and the kit's own parts follow the design system.**
  Every focus ring is the reference's one ring, 1.5px of `--focus-ring-color` at full
  strength (2.28 drew 2–3px of the host ring at 45–60%, measured 2.82:1 on the rail and
  2.90:1 on the top bar), and a focused rail tile is drawn at full strength, because its
  0.6 resting opacity dimmed the ring with it. The kit's primary button is the brand fill
  (`--button-primary-bg` / `--button-primary-fg`), not the ink `--primary`; its
  secondary button is `--secondary`; its selected segment is `--segment-selected`, not
  a raised page-colour tile. `OxyChat`'s Ask is the primary pair (it was white on the
  dark link blue, 2.69:1) and its field and buttons take `--input-radius` and
  `--button-radius`. The ⌘K hint is 11px, the reference's smallest step. The Today
  clock keeps its whole 44px reach on a phone (its neighbour's reach took its right
  edge). The kit's segment track is `--segment-track`, so the selected segment steps off
  it as on the reference's desk strip (1.27:1 light; on the old track it was 1.00:1). The
  phone tab bar's current tab, icon and label, stays the accent blue 2.28 drew, now the
  theme's `--link` (7.77:1 on the bar in light, 7.09:1 in dark; the floors are 4.5:1 for
  the 11px label and 3:1 for the icon), with its label at 600: on a phone the bottom
  tab bar is the one selection drawn in blue, while the desk's navigation, tabs and
  segments keep a monochrome selection. In the top bar the breadcrumb's "/" is the muted
  ink at full strength (6.85:1 light, 8.25:1 dark; at 40% it was 1.88:1 and 2.29:1,
  every desk screen's only text under 4.5:1), the home link takes the one ring instead of
  the browser's outline, and the Today clock is drawn in the shell's sans face with
  tabular figures, not monospace. `--secondary`, `--segment-track`,
  `--segment-selected`, the current tab's `--link`, the "/" and the 11px are switched on
  `--oxy-theme-contract` rather than read as plain
  names, because apps set those names for themselves; the clock's face and the home
  link's ring switch on it through a style query, which no colour mix can carry.
- **With the theme, the kit's tones are the design system's status family**, the one the
  desk draws, so one status no longer reads two ways. The kit mixed its own from the
  destructive and success tokens: a warning pill was `#573e00` on `#dbd4c0` beside the
  desk chip's `#865108` on `#fbf0ce`, an error pill `#782420` on `#e3cbcc`, and the dark
  row dots `rgb(218,161,0)`, `rgb(250,142,142)` and `rgb(170,170,179)`. Now a
  `PhoneCard` status pill is the reference's chip pair (`--status-*-bg` with
  `--status-*`; neutral `--status-neutral-bg` with `--dim-foreground`), a `PhoneKpiStrip`
  delta the status ink (neutral `--muted-foreground`), and a `PhoneRow` dot `--dot-*`
  (neutral `--status-neutral-series`). Measured on the kit's own surface, the pills read
  5.06:1 or more light and 6.53:1 dark, the deltas 5.63:1 and 8.05:1, the dots 3.42:1 and
  4.93:1; 56 contrast cases hold them, each on the ground the kit draws it on. Switched
  on `--oxy-theme-contract`, because Store Ops sets the status names for itself.
- **`PhoneTabItem.badgeTone`.** A tab badge is the shell's red, as before, unless it has a
  tone: then it is the kit's tone pill, and with the theme the reference's tab count, the
  tone's status pair or, for `neutral` (a count that is just a count), `--muted` in the
  muted ink. More's dot takes the strongest tone behind it once every badge there has one.
- **Theme names for the reference's own parts:** `--segment-track`,
  `--segment-selected`, `--btn-surface`, `--btn-surface-hover`, and the status dots
  `--dot-success`, `--dot-info`, `--dot-warning`, `--dot-error`, light and dark, from
  the reference's values. Light `--dot-success`, `--dot-warning` and `--dot-error` are
  corrected with a comment: on a selected row over the light canvas the reference's
  `#22c55e`, `#f5b000` and `#ef4444` measure 1.71:1, 1.42:1 and 2.85:1, under the 3:1 a
  status mark needs. Each takes the colour closest to the reference's at the same hue that
  clears 3:1 on every light ground a dot sits on (the canvas, the card, `--muted`, a
  selected row on either, the segment track and selected segment, the shell rail at rest
  and selected, the top bar, white): `#059341`, `#a5770d` and `#eb3c3e`, 3.02:1 or more on
  the worst of them. Light info and all four dark dots keep the reference's values, which
  clear 3:1 on every ground of their mode (dark info 3.44:1 at worst). 32 more contrast
  obligations hold them, each dot on each of those grounds (40 dot pairs in all).

### Fixed

- **A focused shell or kit control shows focus under forced colours.** Each draws a
  transparent 2px outline beside its ring: invisible otherwise, it is what Windows
  contrast themes paint, since they drop the box-shadow rings.
- **No ⌘K hint on a phone on its side.** At 844x390 the Ask button is wider than the
  640px breakpoint, so it showed the keyboard hint, at 10px, to a person with no
  keyboard. The hint is hidden whenever the phone layout is on.
- **A corner computed from the radius never goes negative.** Every
  `calc(var(--oxy-shell-radius) - Npx)` is clamped at 0, so a zero radius gives a
  square corner by value rather than by the browser dropping an invalid length.
- **No `PhoneSegmented` label is cut while there is room.** Segments are equal while every
  label fits an equal share, as before; a label that does not keeps its whole width and the
  others share the rest (at 320px "Attention (12)" was cut beside options with room to
  spare). A row still too wide for the screen scrolls sideways, without a bar, faded on the
  edge with more options beyond it, and keeps the selected option wholly in view, clear of
  the fade. A row that fits lays out as it did, with or without the theme.
- **A `PhoneCard` figure's value is never cut through a glyph.** Its parts wrap onto a second
  line rather than run past the column's edge ("3.73" and "vs 4.14"), text alone that still
  does not fit ends in an ellipsis, and an element of the app's that holds only text wraps
  inside itself; the whole value stays in the DOM, so a screen reader reads all of it. This covers an app's own `oxy-phone-card__figures` list too. A value that
  fits lays out as it did. With the theme, a card has one figure column per figure (up to
  three), so two figures share its width rather than wrapping beside an empty third column.
- **With the theme, a `PhoneSection`'s title lines up with the page title and its cards.**
  2.28's 4px inset (the reference phone's too) set it 4px right of both, and its action 4px
  in from their right edge. Without the theme it keeps the 4px.
- **With the theme, a `PhoneSheet`'s Back shows its focus ring only when the sheet was opened
  from the keyboard** (the control that opened it showed focus, as the browser judges it).
  Back still takes focus on open; a tap, a click or a sheet open on arrival no longer rings
  it, which Chrome's guess for a script's focus did. Without the theme, focus is as 2.28 set it.

## [2.28.1] - 2026-11-11

### Fixed

- **Closing a PhoneSheet puts the page back exactly where it was.** The scroll lock
  froze the page behind but did not remember its position, so a list that rendered
  shorter while a sheet was open (or in the commit that opened it) came back at the
  top, and a Back could land on the browser's saved, clamped position. The lock now
  keeps the position the person left, puts it back when the last sheet (or the Ask
  panel on a phone) closes, and holds it for a second while the list is still too
  short or a Back lands. It lets go the moment the person touches the page, anything
  else scrolls it (an app bringing a saved row into view), the URL is another page's,
  or `PhonePage`'s `scrollKey` starts a new tab at its top.
- **A phone on its side gets the navigation drawer instead of a 32px rail.** At
  844x390 the rail's items were 32px, and at 44px a workspace's apps do not fit the
  height. Under `NAV_SHEET_QUERY` (below 768px, or a coarse pointer no taller than
  500px) the shell shows the menu button and its 44px drawer rows; a rail still
  shown there (`hideTopBar`, an app's own `ShellRail`) has 44px items. A tablet and a
  desktop keep the rail as it was.
- **A read that answers 200 without rows no longer takes the app down.** `useQuery`
  cached the body before reading rows from it, so the next component mounting the
  same query threw `rows.map` of undefined inside the SDK's effect and React
  unmounted the app. Such a body is now an `OxyApiError` with code `malformed_read`
  in the hook's `error`, never cached, and `refetch` recovers; `useSemanticQuery`
  reports the same error instead of a TypeError. A body cut off mid-read keeps its
  own (network or abort) error.

## [2.28.0] - 2026-11-10

### Added

- **Ask an agent and get the answer in one call.** `useAskAgent()` (and `askAgent`,
  for code holding a fetcher) starts an ask and waits for it, up to 45 s
  (`waitSeconds`), returning its `status` and the `answer`, the `error`, or the
  agent's clarifying `question` and `suggestions`. An ask still going when the wait
  runs out comes back `status: "running"` with its `runId` and `threadId`: it keeps
  running, and `useAgentRun`'s stream or a later ask on the same thread picks it up.
  For a chat UI keep `useAgentRun`; this is for a button that fills in a sentence or
  a batch over many rows. Needs a server with `wait_seconds` on asks (#4040); an
  older one answers every ask as `running`.

## [2.27.3] - 2026-11-10

### Fixed

- **The phone's Back closes the top bar's Today panel.** The panel held no history
  entry, so Back with it open left the app. In the phone layout (`PHONE_LAYOUT_QUERY`)
  an open panel now holds one in the same coordinator as `PhoneSheet` and the drawer:
  Back closes it and the app stays where it was. A row or the "Open Oxygen home" link
  replaces that entry, as a drawer row does, so Back from the next page returns to the
  app. A tablet (a store's kiosk among them) and a desktop hold no entry, as before;
  `<OxyShell plainClock>` has no panel at all.
- **Ask Oxygen covers a phone's screen instead of squeezing the app.** Docked beside
  the app as on a desktop, the panel took `min(23rem, 85vw)` of a 390px screen and
  left the app a ~60px column, its text wrapping a letter a line and the tab bar's
  labels cut. In the phone layout (`PHONE_LAYOUT_QUERY`, upright or on its side) the
  open panel is now a fixed full-screen layer: the app keeps its width behind it and
  is `inert` until it closes. Back closes it (one history entry, as Today holds), as
  does its close button, now 44px like its other header buttons. It follows the visual
  viewport, so the composer (16px) sits above the keyboard. "Open chat in Oxygen"
  replaces the entry rather than leaving it behind. A tablet and a desktop keep the
  docked side panel exactly as it was.

### Added

- **`<PhoneTabBar historyEntry>`: the phone's Back returns to the first section.**
  Opt-in, off by default. `PhoneTabBar` taps push nothing, so in an app that keeps its
  section in state (or replaces the URL with it) Back after switching sections leaves
  the app. With `historyEntry` on, Back works as a native app's bottom navigation
  does: from any section but the first it calls `onSelect` with the first item's id,
  and from the first it leaves. The bar holds one entry while away from the first
  section, however many tabs are tapped, so Back never walks through every tap. Picks
  from More count the same, Back with More open closes More first, and an app opening
  on another section gets the entry too. Only in the phone layout. **Leave it off when
  `onSelect` pushes history** (a route or `?tab=` per section): that router already
  steps Back between sections, and with both, Back swaps between two sections forever
  and never leaves the app. That is why it is not the default.

## [2.27.2] - 2026-11-09

### Fixed

- **The phone kit's controls are at least 44px to tap.** Measured on phones in
  2.27.1: `PhoneFilterChip` was 36px tall, `PhoneSegmented`'s segments 40px, and a
  clickable `PhoneRow`'s button 39px inside its 56px row. The chip is now 44px, the
  segments 44px in a 48px track, and the row's button is the row's full height and
  runs from its left edge (the row is as tall as before and nothing in it moves). A
  clickable `PhoneCard`'s button takes in the card's padding above and below its text,
  so a one-line card's is 44px, not 20; the card looks the same. `PhoneHint` keeps its
  24px ⓘ and its 44px reach, which no longer loses 2px to a row right under it.
- **The top bar's controls answer a tap within 44px in the phone layout.** The menu
  button (36px), the Today clock (28x24), Ask, the update pill, the drawer's close
  (32px), and a button or link an app puts directly in the bar with `topBarExtra` (an
  account menu, 38x32) each get an invisible hit area at least 44px each way, centred
  on it. Nothing drawn grows; upright, the Today icon gets 2px either side so a 32px
  neighbour's reach does not take from its own. Only under `PHONE_LAYOUT_QUERY`: a
  landscape touch tablet, such as a store's kiosk, and a desktop keep the bar exactly
  as it was. On an app's own control the reach is its `::before`, in the base layer:
  the app keeps its own `position`, and in the phone layout the shell owns that
  `::before`, so a badge on such a control belongs in a child element.

## [2.27.1] - 2026-11-06

### Added

- **`<OxyShell plainClock>` keeps the top-bar clock a plain time.** No Today
  button, no Today panel, no `GET /api/home/widgets` read and no clock icon at phone
  width: the clock is the 2.23 `WorkspaceClock`. For a screen that is not one
  person's, such as a store's shared tablet. The default is unchanged, the clock
  opens Today.

### Fixed

- **A phone sheet's Back no longer leaves the app under the platform's runtime.**
  The runtime turns a push made before the person has touched the page into a
  replace, so a `PhoneSheet` or drawer open at load (a pasted link, a reload) had no
  history entry under it, and its Back and the phone's Back landed on the page before
  the app. The coordinator now pushes through the runtime's own opt-out, for its push
  only, so an app's boot-time pushes are still made replaces and the app adds nothing.
  It also stops assuming a push landed: where one did not (another rewriter, an older
  host), the sheet closes without a step off the page, and the entry is made on the
  first activation. Picking a drawer row with no entry under it navigates rather than
  replacing the page.
- **A reload with a sheet open reuses that sheet's entry.** It used to stack a new
  one each time, each with a URL that opened the sheet again on the way back down.
  Marks written by 2.27.0 are not reused, since they may sit on an entry that was
  never pushed.

## [2.27.0] - 2026-11-04

### Added

- **Phone kit in `@oxy-hq/sdk/shell`: the pieces a custom app's phone view is
  made of.** `usePhoneLayout()` (with `PHONE_LAYOUT_QUERY`) is `true` on a phone
  upright or on its side, so an app renders
  `phone ? <OrdersPhone /> : <OrdersDesktop />` from the same data hooks and
  leaves its desktop layout as it is. The view is built from `PhonePage` (a
  frame that scrolls with the shell, with 16px safe-area gutters and a bottom
  dock), `PhoneTabBar` (up to five slots, past five a More sheet),
  `PhoneSheet` (full screen, Back and Escape, focus in and back, the page behind
  locked, the phone's Back closes only the top sheet), `PhoneStickyAction` and `PhoneButton` (48px), `PhoneKpiStrip`,
  `PhoneSection`, `PhoneRow`, `PhoneCard` and `PhoneCardList` (a table row as a
  card with up to three figures; two columns on a phone on its side),
  `PhoneSegmented`, `PhoneFilterChip` and `PhoneHint` (an ⓘ that explains on a
  tap, replacing hover-only tooltips). Styles ship in `shell.css` under
  `oxy-phone-*` and use only the shell's tokens, so they follow the host theme
  and a `.dark` ancestor, with corners from the app's `--radius` (at `0`, every
  control is square; only status dots stay round), text in the app's `--font-sans`
  when it has one, and Phosphor glyphs drawn inline, so there is no new dependency.
  Inside a phone page text stays at 11px or more, actions at 44px or more, and
  small fields are raised to 16px. An app that renders no phone view gets only
  the shell fixes below.

### Fixed

- **The shell works better on a phone.** On a touch phone, upright or on its
  side, small text fields inside `OxyShell` are raised to 16px, so iOS Safari no
  longer zooms the page when someone taps a filter or a search box (it zooms on
  anything smaller and does not zoom back). The rule only raises: a field set
  larger anywhere keeps its size. It reaches Tailwind's `text-3xs`, `text-2xs`,
  `text-xs` and `text-sm`, and any field no class sizes. **Not covered, and still
  under 16px:** an arbitrary small size (`text-[11px]`), another `--text-*` token
  of the app's own, and an unlayered `font-size` rule under 16px; nor a dialog an
  app portals to `<body>`, which is outside the shell. On any touch screen the
  workspace link in the top bar's breadcrumb, the way home from every app, fills
  the bar's height instead of its 20px text box. The Today popover's height on a
  phone follows the visible screen (`100dvh`), so Safari's toolbar no longer
  covers its last rows. A mouse-driven desktop and a tablet's field sizes are
  unchanged.

### Changed

- **The shell's top bar no longer shows "Sys: Connected".** `SystemIndicator`
  renders nothing while the browser is online and a red "Offline" when it is
  not. It only ever mirrored `navigator.onLine`, so the pulsing green dot was a
  light that could not go out. The pulse animation and the mono "Sys:" label
  are gone; an app that placed `SystemIndicator` itself needs no change.

## [2.26.0] - 2026-11-02

### Added

- **preact 11 for `@oxy-hq/sdk/email`.** The `preact` peer range is now
  `^10.0.0 || ^11.0.0`, so an app can move its email templates to preact 11
  without a peer warning; the `functions` template from create-oxy-app 0.10.0
  starts on it. `render(Component, props)` is unchanged and the HTML is the
  same on both majors, with one exception that comes from preact itself:
  **preact 11 ignores `defaultProps` on a function component**, without an
  error (it moved to `preact/compat`), so a template that set
  `Greeting.defaultProps = { name: "friend" }` renders the prop as missing.
  Give the default as a default parameter (`function Greeting({ name =
  "friend" })`), which works on both. Numeric styles still render with `px`
  (`padding: 24` → `padding:24px`): preact 11 dropped that from its DOM
  renderer, but email HTML is serialized by preact-render-to-string, which
  keeps it. A new test bundles the renderer as `oxyc publish` does and runs
  it in a bare V8 context with no Node globals, so a later preact release
  that needs a timer or `TextEncoder` fails CI instead of failing in the
  Functions isolate.

## [2.25.0] - 2026-11-01

### Added

- **Today panel from the top-bar clock in `<OxyShell>`.** The clock is now a
  button. It opens a "Today" panel listing the viewer's home widget cards
  from every app they can open (`GET /api/home/widgets?org=<slug>`), so an
  item that needs them is one click away from inside any custom app. Rows
  that need a look come first (level `attention`/`critical`, or a card with
  buttons), then calm ones, then cards that failed ("Couldn't load"); each
  row shows the app icon (or initials), title, headline and a small ring
  when the view reports progress, and is a plain link (same tab) to the
  view's link, else the app. The footer opens Oxygen home. Nothing is
  requested until the panel is first opened; a failed request shows
  "Couldn't load Today." and never reaches the host app. Escape, a press
  outside and tabbing away close it; Escape returns focus to the clock. The
  panel arrives and leaves like Oxygen's overlays and fades only under
  reduced motion; its styles (`oxy-today-*`) ship in `shell.css`, so
  upgrading is enough. On a phone the clock shows as an icon and the panel
  spans the width. No new exports; `WorkspaceClock` is unchanged, and the
  button appears only in the wired `OxyShell` once its org is known.

## [2.24.0] - 2026-10-31

### Added

- **`@oxy-hq/sdk/motion.css`: Oxygen's motion language, for custom apps.**
  The same file Oxygen's web-app loads: duration tokens
  (`--oxy-duration-instant/fast/base/slow/focal`, 80/120/160/240/600 ms),
  curves (`--oxy-ease-out/in/in-out`), and app-wide rules keyed on the
  `data-slot` and `data-state` attributes shadcn/Radix render: dialogs,
  sheets, menus, popovers, selects and tooltips arrive in 160–240 ms on an
  expo curve and leave faster, settling out of their trigger (scale 0.97, a
  4px nudge) rather than popping. A shadcn button gives under a press, through
  a rule in `@layer components`, so an app's own transition and scale classes
  on a button still win; to ease the press, include `scale` in the button's
  transition list.
  Reduced motion keeps the fades and drops all travel. `shell.css` imports it,
  so an app on `<OxyShell>` gets it by upgrading. A Tailwind app maps the
  tokens in its `@theme` (the create-oxy-app templates show how) so its own
  `transition` and `ease-*` utilities move like Oxygen too.

### Changed

- **`<OxyShell>` moves on the shared tokens.** The rail, top bar, Ask dock and
  phone drawer took their timing from ad-hoc values (0.15s, 0.2s, 0.25s,
  `ease`); they now use `motion.css`. The rail tooltip nudges 4px instead of
  8px. Under reduced motion the phone drawer fades instead of not animating at
  all, the tooltip fades without travel, and the live indicator stops pulsing.

### Fixed

- **`useDockPrefetch` is exported from `@oxy-hq/sdk/shell`.** 2.22.0 named it
  as the hook behind the dock's prefetch but did not export it, so an app that
  builds its own chrome from `ShellRail` could not use it. The dock now
  prefetches only where the opened app can tell it came from the prefetch
  (`deliveryType` on its navigation entry), so its open is still counted.
  
## [2.23.1] - 2026-10-30

### Fixed

- **`<OxyShell>`'s rail tooltip is readable in a dark app without a `.dark`
  class.** The tooltip's text is the host's `--foreground`, but in the light
  scope its box was the fixed `--zinc-200` (#e4e4e7). A dark-only app that
  never sets `.dark` got near-white text on light grey (1.08:1, measured on
  two production apps). The box is now the host's `--muted` in both scopes,
  falling back to `--zinc-200` and then #e4e4e7. The web-app's light `--muted`
  is `--zinc-200`, so the product does not change. An app gets this by
  upgrading and republishing.

## [2.23.0] - 2026-10-28

### Changed

- **`<OxyShell>` on a phone: a menu instead of the icon rail.** Below 768px
  the 48px rail is hidden and a menu button at the start of the top bar opens
  a left drawer with the same entries — HQ, Chat, every app — each with its
  name, as 44px rows at full opacity, the current app marked. The rail's names
  were hover tooltips, which a touch screen never shows. A pick, the overlay or
  Escape closes it, and focus returns to the menu button; while open, Tab stays
  inside it, and widening past 768px closes it. It renders after the app's
  content, so an app's own `fixed` bar at z-index 50 sits under it. With `hideTopBar`
  there is nowhere for the button, so the rail stays at every width. An app
  gets this by upgrading the SDK and republishing; nothing to change in its
  code.

### Added

- **`NavSheet`** (from `@oxy-hq/sdk/shell`) — that drawer as a presentational
  component, taking `ShellRail`'s `groups` / `footerItems` / `bottom` plus a
  `title`, for a host composing the shell pieces itself.

## [2.22.0] - 2026-10-28

### Added

- **The dock warms the app you are about to open.** `<OxyShell>` installs a
  Speculation Rules prefetch for the rail's other apps on hover (Chrome and
  Edge), so switching apps from inside one skips the page's round trip. A
  prefetch, never a prerender: nothing runs for a hover. `useDockPrefetch` is
  the hook behind it.

### Changed

- **`<NotificationsBell>` opens another app's notification, or a platform
  notice, in this tab**, as Oxygen's home page and dock now do, instead of a
  named tab per app (`oxy-app-<org>-<app>`). An absolute URL still opens in a
  new tab. Marking an item read is a `keepalive` request, so leaving the page
  does not cancel it.

### Removed

- **Source for Data Apps (`.app.yml`), which the server no longer serves.**
  Oxygen removed Data Apps (every `/apps/*` route now answers 404), and this
  deletes the client code that called them: `OxyClient` (`listApps`,
  `getAppData`, `runApp`, `getDisplays`, `getFile`, `getFileUrl`,
  `getTableData`), `OxySDK` (`loadFile`, `loadFiles`, `loadAppData`),
  `OxyProvider`, the Parquet reader, the Data App types (`AppItem`,
  `AppDataResponse`, `GetDisplaysResponse`, `DataContainer`, …) and the
  `react-vite-demo` example. **No published API changes:** none of this was
  reachable from any entry point since v2 (see 2.0.0 — the v1 `OxyClient` /
  `OxySDK` stack was dropped from the exports), so the built package is
  unchanged and this is not a major release.

## [2.21.0] - 2026-10-17

### Added

- **`oxy-app.json` has one definition, and it is this package's.** The
  `OxyAppManifest` type now carries every field the server honours —
  `rateLimitPerMinute`, `fetch.maxResponseBytes`, the per-function `storage`
  capability, `description`, `icon`, `art`, `status`, `build`, `environments`
  and `$schema` — each documented with what the platform does with it, and a
  JSON Schema is generated from it: `schema/oxy-app.schema.json`, shipped in
  the package (`https://unpkg.com/@oxy-hq/sdk/schema/oxy-app.schema.json` for
  a manifest's `$schema`) and pinned by a test that regenerates it.
- **`@oxy-hq/sdk/manifest`** — a pure-TypeScript entry (no React, no DOM)
  with the manifest types, the schema (`OXY_APP_SCHEMA`), the two server name
  rules (`isValidSlug`, `isValidFunctionName`, their patterns and sentences),
  `validateOxyAppManifest(raw)` — a dependency-free validator over the schema
  plus the rules it cannot say, returning `{ level, path, message }` issues in
  one wording — and the notification catalogue's checks. `oxyc validate`,
  `oxyc publish`, `@oxy-hq/vite-plugin` and this SDK's own loader all run it;
  the two packages that carried byte copies of `notification-catalog.ts` now
  import it.

### Changed

- The loader (`loadCustomAppManifest`) validates against the schema instead of
  its own hand-written checks. The same manifests are refused, in the same
  sentences (`schemaVersion must be 2 …`, `` `slug` is required … ``,
  `function "x" must enable at least one of route/schedule/airwayStep/webhook`);
  a field the schema does not know is now logged as a warning rather than
  silently dropped, and the resolved `manifest` keeps every field the file
  holds.

## [2.20.0] - 2026-10-17

### Added

- **`ctx.platform.facts()` tells a customer's own use from ours, and prices
  each account's LLM usage.** For an internal app (the accounts view staff
  read); all four fields are optional, since a server older than this release
  sends none of them.
  - Per app, `customerLastActiveAt`: the latest production view by a non-staff
    person in the last 180 days. `lastActiveAt` is unchanged and still counts
    staff's opens, so a customer's app we keep opening no longer looks used.
  - Per app, `people7d`: distinct non-staff people with a production view in
    the rolling seven days `last7d` covers.
  - Per window (`weekly[]` and `last7d`, `OxyPlatformWeek`), `llmCostUsd`: the
    dollar cost of the window's `agentRuns` and every run they delegated to,
    priced exactly as Admin → Metrics prices it. Platform runs and staff
    previews and dry runs are left out, as they are from `agentRuns`.
    `llmUnpricedRuns` counts the runs on a model with no price, which add 0.

## [2.19.0] - 2026-10-16

### Added

- **A notification catalogue in `oxy-app.json`.** The app-level
  `notifications` block labels, groups and ranks the kinds an app's functions
  send — the tree people mute in (a whole app, a category, one kind) and the
  one a phone groups by. `categories` are paths of up to 3 segments
  (`operations/food-safety`; a declared path's parents are implied); each kind
  in `kinds` has a `category` (default `general`), a `label`, a `level`
  (`passive` | `active` | `time_sensitive` | `critical`; a function's
  `"critical": true` still makes it critical) and up to 3 `actions`
  (`{ id, label ≤ 24, function?, destructive? }` — with `function`, a tap calls
  that function as the person, then marks it read). Which kinds a function may
  send is still its own `notify.kinds`. Types: `OxyAppNotificationsManifest`,
  `OxyAppNotificationCategory`, `OxyAppNotificationKind`,
  `OxyAppNotificationAction`, `NotificationLevel`, and
  `OxyAppManifest.notifications`.
- **`ctx.notify({ …, thread })`** — group notifications about one thing
  (`store:${id}`, ≤ 128 characters). Inboxes fold a run of one thread into its
  newest; only a hash is stored, and items carry it as `thread`. The test
  context refuses a blank, over-long or non-string `thread` with the server's
  `InvalidNotifyPayload` wording.
- **`NotificationItem` gains `category` (`{ path, labels }`), `kind_label`,
  `level`, `thread`, `actions` and `url`**, all optional — a server older than
  the catalogue sends none of them and everything renders as before.
  `NotificationsPage.next_before` is the cursor for the next page.
- **`useNotifications({ category, kind, thread })`** narrows the list, the
  polled count and "Mark all read". `category` covers its subtree and names
  this app, so it needs the app id oxy injects. On a server older than the
  catalogue the hook filters the page itself and marks the listed items one
  by one rather than send a `read-all` that server would not narrow.
- **`<NotificationsBell />` shows the catalogue.** Each row names its category
  under the title (nothing for `general`), marks `critical` and
  `time_sensitive` notifications with a leading edge — themeable with
  `--oxy-notifications-critical` and `--oxy-notifications-time-sensitive` — and
  folds a run of one thread into its newest with "+N more"; opening it reads
  the whole run. `collapseThreads(items)` is the same folding for an app that
  draws its own.
- **`@oxy-hq/sdk/testing`:** `createTestContext` refuses a manifest whose
  catalogue publish would refuse, listing every problem;
  `createTestInbox({ manifest })` gives received items the category, label,
  level and actions the catalogue gives them, hashes `thread` as the server
  does (`threadKey`), and answers the `source`, `category`, `kind`, `thread`
  and `before` filters. `checkNotifications(manifest)` and
  `resolveNotificationKind(manifest, kind)` are exported for an app's own
  tests.

`oxyc validate`, `oxyc publish` (before the build) and `@oxy-hq/vite-plugin`
(`pnpm dev` and `pnpm build`) check the catalogue with the same rules as the
server and list every problem at once.

## [2.18.0] - 2026-10-14

### Added

- **`ctx.notify` — tell people in this org something.** A function names
  people (`{ userId }`, `{ role, location? }`, `{ team }`), a declared `kind`,
  a `title`, and optionally a `body`, a `link` inside the app, `email`, `slack`
  and an `idempotencyKey`. Each person gets an inbox row (frontline crew
  included), then push, email or Slack where they can be reached. Needs
  `"notify": { "kinds": { … } }` on the function in `oxy-app.json` and an OLTP
  store for the org. Kinds starting with `oxy.` are Oxygen's own and refused
  (`NotifyKindReserved`). `NotifyInput`, `NotifyResult` and `NotifyTarget` are
  exported from the root, and `createTestContext` enforces the capability and
  the declared kinds in the host's words and records each send on
  `state.notifications`.
- **`useNotifications()` and `<NotificationsBell />` — the inbox inside the
  app.** A custom app opens in its own tab, so people who live in one app
  (crew on a kiosk, a single-app user) never saw Oxygen's bell. Drop
  `<NotificationsBell />` into the app's header: a bell with an unread badge
  that opens this app's notifications, newest first, with "Mark all read". A
  tap on one of this app's opens it in place — `onNavigate(link)` for the
  app's router, else the page navigates to the link under the app's base path;
  another app's or one of Oxygen's own opens where Oxygen would, in a new tab.
  It polls the unread count every 30 s while the tab is visible and fetches
  the list only when opened. `scope: "all"` shows the whole inbox. Inline
  styles only; theme it with `--oxy-notifications-*` CSS variables (it also
  follows `<OxyShell>`'s tokens and Tailwind v4 `--color-*` ones).
  `useNotifications()` is the same data for an app that draws its own. On a
  staging or `dev-*` host it is read-only (`readOnly: true`): read state is
  shared with production, so the bell shows no "Mark all read" and a tap does
  not mark read.

  **Renders nothing where there is no inbox:** a server without
  `/api/notifications`, a page nobody is signed in to, or `pnpm dev` (which
  has no app id; use `scope: "all"` there). It needs a server that takes
  `app_id` on the inbox routes; on one that ignores it, the app's inbox hides
  itself rather than show, or mark read, other apps' notifications.
- **`createTestInbox()` in `@oxy-hq/sdk/testing`** — a `fetch` that answers the
  inbox routes from items a test holds, for `<OxyAppProvider fetcher={…}>`.
  `inbox.receive(state.notifications[0].input)` shows what a function test
  sent with `ctx.notify`.

## [2.17.0] - 2026-10-03

### Changed

- **`useQuery` sends its `params` to the server instead of writing them into
  the SQL.** The hook used to substitute `{{ params.X | sqlquote }}` itself,
  doubling `'` and nothing else. That is DuckDB's and Postgres's whole rule and
  nobody else's: ClickHouse, MySQL, Snowflake and Redshift also read a
  backslash as an escape, and BigQuery reads a backslash and does not read `''`
  as a quote. So a value holding a backslash — `C:\`, or `x\'` — broke the
  query on those engines, or changed what it asked. The browser cannot know
  which engine a project's database is; the server can. The request now carries
  the template untouched plus `params: { … }` for the names it uses, and the
  server writes each string by the rule of the engine that will read it.
  `{{ params.X }}` with no filter is still written unquoted, a number or
  boolean as itself, and a missing or `null` param as `NULL` (a `NaN` or
  infinite number is now `NULL` too, where it used to be written as the word).

  **Needs a server that accepts `params` on `POST /api/projects/{id}/query`.**
  An older one answers `400 invalid request body: unknown field "params"` to a
  query that uses a placeholder; a query with no placeholder sends the same
  request it always did. Not a security boundary before or after: that endpoint
  runs any read-only SQL a signed-in member sends.

## [2.16.0] - 2026-09-23

### Added

- **`@oxy-hq/sdk/testing` — a typed test context for Oxy Functions.**
  `createTestContext(manifest, { function, databases })` returns an
  `OxyFunctionContext` backed by in-memory stores that refuses exactly where the
  host refuses, in the host's own words: the manifest's capability gates
  (`secrets.write`, `email.send`, `org.read`, `storage.read` / `storage.write`,
  `oltp`, `airhouse`), the `destinations` allowlist and the customer-warehouse
  rule, `ctx.tx` on a non-Postgres database, `warehouse.upsert` where
  `ON CONFLICT` does not parse, `ctx.fetch`'s SSRF allowlist and byte cap. Every
  refusal is quoted from the host's source and held there by a Rust drift test,
  so a reworded refusal reaches an app's tests on its next SDK bump rather than
  never. Reads answer from a byte copy of the platform's shape zoo, so a
  `UInt64` above `i64::MAX` arrives as a string in a test as it does in
  production; `t.state.<store>.zoo()`, `.table(name, columns)` and `.raw(name,
  rows)` seed rows, the last marked `source: "author"` on every read of it.
  `t.calls`, `t.ops()`, `t.callsTo(op)` and `t.override(op, impl)` are typed by
  the host's closed `HostOp` list, and `t.run(fn)` evaluates a handler with the
  isolate's absent globals (`Buffer`, `TextEncoder`, `process`, …) removed.
  What it is not: a server, an engine, or a replacement for `oxyc checks run` —
  a test that passes here and fails there has found the host's words drifting
  from its behaviour, which is a platform bug to file. Spec and open questions:
  `internal-docs/sdk-testing-context.md`.

## [2.15.0] - 2026-09-23

### Added

- **`OxyFunctionRequest` declares `method` and `headers`.** The host has always
  sent `{ method, headers, body }` (`req_json` in `runtime.rs`); the type named
  only `body`, so the webhook-verification example in the functions guide —
  `req.headers["x-hub-signature-256"]` — was a type error against the SDK that
  documents it. Header names are keyed lower-case, a header sent twice collapses
  to its first value, and a scheduled or Airway run reports `POST` with `{}`.
  Nothing about the runtime value changed.

## [2.14.0] - 2026-09-23

### Added

- **`ctx.crypto` is declared on `OxyFunctionContext`.** The host has bound
  `ctx.crypto.hmac`, `ctx.crypto.verifyHmac` and `ctx.crypto.timingSafeEqual`
  since they shipped, and the authoring guide documents them, but the context
  type never declared them — so the documented webhook-verification call was a
  type error for a thing that works. `OxyCryptoApi`, `OxyHmacInput` and
  `OxyVerifyHmacInput` are exported. Typed from `__buildCtx` in `runtime.rs`:
  synchronous (no `await`);
  `algorithm` defaults to `"sha256"`, `encoding` to `"hex"`; `key` and `data`
  are required strings; `signature` and both sides of `timingSafeEqual` accept
  an absent value, because the host answers `false` for one rather than
  throwing.

### Fixed

- **`ctx.query` resolves to `{ rows, truncated }`, as the host has always sent
  it.** The type said `OxyFunctionRow[]`. A function that indexed or iterated
  the result compiled and failed on its first call (`rows.map is not a
  function`; `.length` reading `undefined`), while the docs, the scaffold and
  the platform canary already destructure `rows`. If you typed against the old
  shape, change `const rows = await ctx.query(sql)` to
  `const { rows } = await ctx.query(sql)` — the runtime value is unchanged.

## [2.13.1] - 2026-09-22

### Fixed

- **An aborted request no longer strands a fetching hook on `loading: true`.**
  `useSemanticQuery`, every metric-tree hook, `useWorldModelGraph`,
  `useWorldModelInstances`, `useMeasureBreakdown`, `useProcedureRun` and
  `useAgentRun` returned early on any `AbortError`, matched by name. Their own
  teardown is already marked (the per-run `cancelled` flag, or the run's
  `AbortController`), so the name check only ever fired for an abort the hook
  did NOT cause — a fetcher carrying its own timeout, a dev-proxy socket drop,
  a navigation. That read as `loading: true, error: null` for the rest of the
  page's life: skeletons with nothing to explain them, and a runner parked on
  `"running"`. Silence is now decided by whether we tore the run down; every
  other abort is reported as the failure it is.
- **An abort surfaced this way no longer reads as "The user aborted a
  request."** — no user did. It is reported as "request was interrupted (the
  connection dropped or timed out)", carrying the original as `cause`. The
  error's name is used only to word an error already being reported; whether
  to report at all is still decided by the hook's own teardown.
- **`useAgentRun`'s reconnect budget counts consecutive dead windows, not
  windows.** Five was the ceiling for the whole run, so a long stream that
  reconnects — a `fetcher` with its own request timeout, a proxy recycling the
  connection, an HTTP/2 `GOAWAY` — was reported `failed` after five windows
  even though every one of them delivered events. A window that made progress
  now starts the count over, whether it ended in a transport error or a
  graceful EOF; five windows that deliver nothing still give up. The server
  resumes from `Last-Event-ID`, so a reconnect never re-delivers and progress
  always means new events.
- **`refetch()` works on the metric-tree and world-model hooks.** The nonce it
  bumps was missing from the effect's dependency list, so every metric-tree
  hook plus `useWorldModelGraph` / `useWorldModelInstances` ignored it
  entirely — a panel whose read had failed could not be retried at all.
  `useMeasureBreakdown` has no `refetch` of its own: it is re-run by changing
  its `entityId` / `keyValue` / `measure`.

## [2.13.0] - 2026-09-09

### Added

- **`signOut(fetcher, links.login)` in `@oxy-hq/sdk/shell`, and `links.login`
  on the shell context.** An app ends its viewer's platform session with
  `GET /api/logout` and leaves for the product's login page with itself as
  `return_to`. On an enrolled tablet that page is "Who's on shift?", and the
  next PIN comes back into the app as that person; elsewhere it is the
  ordinary sign-in. `signOutUrl` is the pure half. A refused logout throws so
  the caller never navigates away from a session that still exists. The
  server names the login page because a custom-app subdomain cannot derive
  the product host.

## [2.12.0] - 2026-09-07

### Added

- **`ctx.org.places()` and `ctx.org.assignments()`.** The org's locations
  (hierarchy via `parent_id` and a tenant-named `kind`, lifecycle `status`,
  `timezone`, and `external_ids` — what Toast, a camera console or payroll
  call the place) and the roster (who holds which position where, and under
  whom). Same `org.read` capability as `people()`, same fail-closed refusal
  without it; `assignments()` is scoped to people who can reach the app, as
  `people()` is. Types `OxyOrgPlace` and `OxyOrgAssignment`. This is the
  platform half of "where you work decides what you see": an app reads the
  roster instead of keeping its own `staff` and `locations` tables. Design:
  `internal-docs/operating-graph.md`.
- **`ctx.user.reach`.** Where the caller may act, decided by the platform from
  their assignments before the function runs: `{ everywhere, via, locations }`
  — a system invocation, an app admin or a holder of an org-wide position
  everywhere; an assigned person exactly their places; an unassigned member
  everywhere and an unassigned frontline worker nowhere. A lookup failure
  lands on nowhere.
- **`@oxy-hq/sdk/ops`.** `reachOf`, `reaches`, `requireReach` (403
  `OutOfReach`), `predicate` (the WHERE fragment), `isAdmin`, `adminOnly` —
  Store Ops's `functions/access.ts` lifted into the SDK minus its roster SQL.
  Tighten, never widen: an absent reach reads as nowhere, including for a
  system invocation on a server without the graph.
- **Place in the semantic model.** A view's primary entity may declare
  `binding: { registry: locations, system: toast }`; with it,
  `useWorldModelInstances` items carry `location` (`{ id, name, kind,
  parent_id }`) when the key is mapped, `useWorldModelInstances(id, { scope:
  "reach" })` keeps only the instances the viewer reaches (`withheld` counts
  the rest), and `ctx.semantic.query({ ..., scope: "reach" })` — and the
  browser semantic query with `scope: "reach"` in its body — pins the query to
  the caller's places server-side. Toast order events now carry `location_id`
  / `location_name` when the restaurant GUID is mapped.
- **`useIdentity()`** (`@oxy-hq/sdk/shell`): the viewer in one shape on every
  server version — `id`, `name`, `email` (`null` for the crew), `picture`,
  `kind`, display-only `reach`. The shell context's `user` gains `id`, `kind`
  and `reach` on servers that carry the graph.

## [2.11.0] - 2026-09-06

Scenario forecasting: three metric-tree hooks for the what-if canvas, split by
what each one costs — documented in `docs/build/sdk/hooks.mdx` under "Scenario
forecasting".

### Added

- **`useBaseline` / `client.metricTree.getBaseline`** — values every node
  reachable from a set of levers over a window, and fits a coefficient for any
  driver edge whose `.view.yml` declares none.
- **`useProjection` / `client.metricTree.getProjection`** — bucketed history
  for the levers and everything downstream, plus the forecaster's forward
  curve. Returns the baseline curve only: the scenario's second curve is
  composed client-side from this and a `usePredict` result, so editing a lever
  never costs a query. A series carrying `refusal` (most often too little
  history to fit) is a stated absence, never a flat forward line.
- **`usePredict` / `predict()` take an options bag (`{ values, coefficients }`)**
  — feed `useBaseline`'s `values` and `fitted` straight through so an
  undeclared driver edge propagates instead of silently dropping its
  downstream measures from `impacts`. Existing calls with no second argument
  are unaffected.
- New exported types: `BaselineInstance`, `BaselineRequest`, `BaselineResponse`,
  `FittedDriver`, `ForecastPoint`, `HistoryPoint`, `MeasureProjection`,
  `MeasureValues`, `PredictOptions`, `ProjectionGranularity`,
  `ProjectionRequest`, `ProjectionResponse`, `UnvaluedNode`, `UsePredictOpts`.
- `DriverForm` grows five shapes (`quadratic`, `cubic`, `sqrt`, `inverse`,
  `linear-log-quadratic`) to match what airlayer can already emit — a tree
  carrying one of these edges no longer types as a value the union couldn't
  hold.
- `MetricEdge.operator` (`"add" | "sub" | "mul" | "div"`, absent means `add`)
  and `MetricEdge.form_declared` (whether the shape was authored in YAML or
  inferred by the fit).
- `MetricNode.drillable` — whether a measure can be drilled into; serialized
  rather than re-derived, since `measure_type` alone misses eligible
  composites.
- `MetricTree.warnings` — refusals raised while building the tree, e.g. a
  driver declaring both `coefficient:` and `coefficients:`.
- **`useTrack` events name their app.** `useOxyApp()` now returns `appId`
  (from `window.__OXY_APP__`), and each tracked event carries it as `app_id`.
  The events endpoint is keyed by workspace, and a workspace can publish
  several apps — without this the server attributed an event to *an* app in
  the workspace. Bundles built against an older SDK keep working; the server
  falls back to the old lookup when `app_id` is absent.

### Changed

- **`ctx.user.email` is `string | null`.** It was typed `string`; the runtime
  has sent `null` for a frontline worker — a crew member enrolled by PIN, with
  no mailbox — since workers existed. Source-breaking for an app that hands
  `ctx.user.email` to something that wants a `string` (the `functions`
  scaffold's `notify.ts` did, and now answers 400 when there is nobody to send
  to). That null is the one field that tells the crew from the office inside a
  function.

## [2.10.0] - 2026-09-03

### Changed

- **A function's HTTP status now reaches the caller.** `readFunctionSseStream`
  throws a `FunctionStatusError` when a function returns a non-2xx, carrying
  `status`, the parsed `body`, and the logs captured before it. Previously the
  server hardcoded `{"status": 200}` in the terminal frame and dropped the
  isolate's status, so a handler answering 400, 403 or 409 resolved as an
  ordinary success and every caller had to infer rejection from the body's
  shape.

  **This is a behaviour change.** An app that reads `{ error: … }` out of a
  resolved value will now see a rejection instead:

  ```ts
  try {
    await invoke({ pathId });
  } catch (e) {
    const err = e as FunctionError;
    if (err.status === 409) { /* everyone already holds it */ }
  }
  ```

  Two things keep it from breaking apps that do not return a non-2xx: a missing
  or non-numeric status is treated as success, so an app talking to a server
  that predates this is unaffected; and the check is a 2xx range rather than
  `!== 200`, so 201 and 204 stay successes.

  Requires an oxy server carrying the matching change; against an older one the
  behaviour is unchanged.

### Added

- `FunctionError`, `FunctionLog` and `FunctionResult` are exported. They were
  the SSE reader's types and had never been re-exported, so a consumer could not
  name the value a `catch` gives them.

## [2.9.1] - 2026-08-21

Review corrections to 2.9.0, which had not shipped yet — folded in rather than
left as a footnote, since the wording they fix is the contract itself.

- **`kind: "system"` also covers a manual *Run now***, not just cron and Airway.
  2.9.0 documented `"system"` as "no human behind it"; an operator clicking Run
  now in the admin console is a human, and the job trigger deliberately routes it
  down the same owner-identity path. The field now means *no caller to attribute
  this to* — which is the honest claim, and the one a function can act on. The
  triggering operator is still unreachable; carrying them through the task
  payload is a follow-up on the server.
- `ctx.user.teams` is now sorted **case-insensitively**. Byte order put every
  lowercase team name after every capitalised one, which renders as unsorted.

## [2.9.0] - 2026-08-21

Fills out `ctx.user`. A function could previously answer "who is calling" with an
id, an email, and a per-app role — enough to gate on, not enough to greet, label,
or explain with, and with no way to tell a human apart from a cron tick.

- **`ctx.user.name` / `ctx.user.picture`** — display identity, server-side. The
  workaround was passing them up from the client, which is forgeable and so
  defeats the point of reading identity from `ctx` at all.
- **`ctx.user.orgRole`** (`"owner" | "admin" | "member"`) — their standing in the
  owning org, absent for a staff break-glass visitor. Informational by design:
  gate on `appRole`, use this to explain ("ask your org admin to connect a
  warehouse"), label, or route.
- **`ctx.user.teams`** — the org teams they belong to, name-sorted and scoped to
  this app's org. Descriptive: a team confers something on an app only through an
  app team grant, which `appRole` already folds in.
- **`ctx.user.kind`** (`"user" | "system"`) — the supported way to tell a routed
  invocation from a background one. `"system"` means *no caller to attribute
  this to*, which also covers an operator's manual **Run now**: those run under
  the org owner's id with every caller field absent, so they still read
  `appRole: "admin"`, and the triggering operator is not reachable. The
  email-sniffing check this replaces (`endsWith("@system.oxy")`) was never a
  contract.
- **Fixed: `ctx.user.orgId` was `undefined`.** The host serialized the field as
  `org_id` while these types and every doc said `orgId` — so a tenant filter
  written against it compared against nothing. The host now sends `orgId`, and
  the runtime keeps `org_id` populated so functions written against the shipped
  behaviour keep working. **If a function of yours filters SQL on the org id,
  re-read that line.**
- New exported types: `OxyOrgTeam`, `OxyIdentityKind`.
- `teams` and `kind` are **optional** on the type. A server older than this
  release doesn't send them, and a required type would have promised otherwise:
  `ctx.user.teams.some(...)` throws there, and `kind === "system"` silently reads
  `false` — routing a cron tick down the human branch, the exact bug `kind`
  exists to prevent. There is no safe inference for an absent `kind` in either
  direction; mark the schedule's `input` if you must support one.

Full contract, including what is deliberately withheld from apps:
`internal-docs/custom-apps-user-identity.md`.

## [2.8.0] - 2026-08-02

Makes email attachments actually reachable from an Oxy Function. `content` was
documented as base64, but the Functions isolate is bare `deno_core` — no
`deno_web`, and a V8 predating `Uint8Array.prototype.toBase64` — so `btoa` was
`undefined` and there was no way to produce that base64 at all.

- **`bytesToBase64` / `base64ToBytes`** — new named exports for binary. Plain
  bundled JS, so they behave identically in the isolate, in Node/vitest, and in
  a browser; and because they take bytes, `bytesToBase64(u8)` cannot be misread
  the way `btoa(u8)` is (the spec stringifies it to `"37,80,68,70"` and encodes
  that text instead of your file).
- `btoa` / `atob` now exist in the isolate (polyfilled in the runtime
  bootstrap), following WHATWG semantics so a helper unit-tested under Node
  behaves the same there. Passing bytes to `btoa` throws and points at
  `bytesToBase64`. These globals are declared for the functions tsconfig only —
  deliberately **not** added to this package's browser type graph, where `btoa`
  is the real DOM one with no polyfill behind it.
- `EmailAttachment.encoding` (`"base64"` default, or `"utf8"`) — attach
  generated text (CSV/JSON/HTML) with no encoder and byte-exact for non-ASCII.
- `ctx.fetch` takes `encoding: "base64"` (`OxyFetchInit`) and echoes it on the
  result. The default UTF-8 decode is lossy, so fetching a binary to attach
  previously returned a silently corrupt file.

## [2.7.0] - 2026-07-27

Completes the anomaly inbox for standalone custom apps. `scan()` and
`explain()` were already in the SDK but 404'd against `/external/api` —
the surface a bundle served from its own origin has to use — because only
the read half of the inbox was mounted there. Both verbs are now exposed,
so `client.anomalies.*` behaves the same from a custom app as from the IDE.

### Added

- **`explain(id, { refresh: true })`** — busts the cached `ExplainResult`
  and recomputes. The server already accepted `?refresh=true`; the option
  was simply unreachable from the SDK.
- **`ScanResponse.pending` and `ScanResponse.failures`** — a scan that
  outruns the 55 s synchronous window (or is debounced within 60 s of a
  previous one) returns `pending: true` with **all counts zeroed**. Those
  zeros are not a "nothing found" result; check `pending` before reading
  them, then refetch with `list()`. `failures` carries per-monitor errors.
- **`Anomaly.dimension_key` / `Anomaly.filters`** — the segment a row
  belongs to. Already on the wire, previously absent from the type, so
  per-segment anomalies couldn't be told apart from chain-wide ones.
- **Exported types** `AnomalyFilter`, `ScanFailure`, `ExplainOptions`.

### Changed

- **`Anomaly.filters`, `ScanResponse.pending` and `ScanResponse.failures`
  are required-nullable, not optional.** The server serializes all three
  unconditionally, so the previous `?` overstated absence — `filters` is
  `null` for a chain-wide monitor and `failures` is `[]` on a clean scan,
  but neither is ever missing. Reading code gets strictly better types;
  code that **constructs** these objects (test fixtures, mocks) must now
  supply the fields.

## [2.6.0] - 2026-07-23

Adds a custom-app **asset store**, **email attachments**, and a
**per-app role** on `ctx.user` — three pieces of one story: an app can
now accept a file, keep it, show it back, email it, and restrict who
sees any of that.

### Added

- **`ctx.storage`** — the app's asset store, covering both kinds of file
  an app produces, in one per-app silo:
  - **Uploaded**: `getUploadUrl()` mints a presigned PUT and the browser
    uploads **straight to S3**, so uploads aren't bounded by the request
    body limit and the bytes never pass through the function or oxy.
  - **Generated**: `put(pathname, body, { encoding: "base64" })` writes a
    file the function itself produced — binary (PDF, PNG, Parquet) is
    first-class, not text-only.

    Full surface: `getUploadUrl`, `getDownloadUrl`, `put`, `get`, `head`,
    `list`, `delete`, `copy`. Gated by new fail-closed
    `storage: { read, write }` capabilities in `oxy-app.json`.

    Notable defaults, and why: **`allowOverwrite` is false** (silently
    clobbering an asset is worse than an error — enforced atomically via
    an S3 conditional write, not a racy check-then-put); **`list` is
    cursor-paginated** (a silo with 100k assets must not become one
    unbounded walk); **download links can live up to 7 days**, SigV4's own
    limit, because a link emailed to a human outlives a 15-minute upload
    window. Every asset is private — reads are always presigned and
    time-boxed; there is no public-access mode by design.

    Keys are confined to the calling app: another app's key is rejected on
    every operation, not just on read.

- **Email attachments** — `ctx.email.send({ attachments: [...] })` with
  `filename`, base64 `content`, optional `contentType`, and `inline` +
  `contentId` for `cid:`-referenced images. Max 20 per send and 10 MiB
  decoded in total; past that, store the file with `ctx.storage` and email
  a presigned link instead (which is the better shape anyway, since the
  file is usually retained regardless).

- **`ctx.user.appRole`** — `"admin"`, `"member"`, or absent, derived
  server-side from per-app membership (with org-owner / Oxy-staff
  break-glass). This is what a privileged in-app surface should gate on:
  unlike a query param or a client-side flag, the client cannot forge it.
  Deliberately *not* the org role — an app admin administers one app
  without holding org-Admin, which also carries billing and member
  management.

## [2.5.0] - 2026-07-22

Universalizes the custom-app shell: a bundle served from any origin can
now drive the wired shell (shell-context, Ask Oxygen) and theme its chrome
to match the host app.

### Added

- **`backendUrl` prop on `OxyAppProvider`** — the SDK resolves its relative
  `/api/*` requests against this origin, so a cross-origin bundle reaches
  the Oxy backend without a same-origin proxy. Opt-in: when unset, the
  fetcher is unchanged.
- **`chromeBackground` / `chromeForeground` props on `OxyShell`** — theme
  the rail + top bar + AskDock by overriding the host tokens
  (`--sidebar-background`, `--foreground`, `--muted-foreground`), which
  every shell sub-scope re-derives from.
- **AskDock history panel** — shows title + relative time ordered by
  `created_at`, keeps and highlights the active chat, and adds a search box
  and a "Show more" control.

### Removed

- **The built-in Settings rail item.** The shell adds no built-in rail
  entries — a bundle that wants a Settings link supplies it via
  `railBottom`.

### Fixed

- `dev` / `build:watch` now emit `dist/shell.css` too (tsdown `onSuccess`
  plus a CSS watcher), so live CSS edits are reflected instead of going
  stale until the next full `build`.

## [2.4.0] - 2026-07-21

Ships the Oxygen workspace shell — the same 48px icon rail + universal
top bar the main web-app renders — as a reusable subpath export, so a
custom app reads as part of the HQ. The web-app consumes these exact
components (oxygen-internal `internal-docs/2026-07-06-sdk-shell-universalization-design.md`).

### Added

- `@oxy-hq/sdk/shell` entry point: wired `OxyShell` + `useShellContext`
  (bootstraps from the new bundle-gated `GET /api/projects/:id/shell-context`;
  degrades to chrome-less rendering on older servers), and presentational
  `ShellRail`/`RailItem`, `TopBar`, `Breadcrumb`, `SystemIndicator`,
  `WorkspaceClock`, `WorkspaceTile`, `ShellTooltip`, `OxyMark`,
  `OxygenFactoryMark`, `workspaceLogoUrl`.
- `@oxy-hq/sdk/shell.css` — namespaced (`oxy-shell-*`) stylesheet; no
  Tailwind required. Follows host design tokens when present, falls back
  to the Oxygen defaults; dark mode via a `.dark` ancestor class.
- `useOxyApp()` is now exported (low-level identity + fetcher access
  without requiring the manifest to be ready).
- **Reasoning trace in the Ask dock** — the same trace the main web-app
  renders: header meta (LLM calls · total time · steps), step rows with
  status, indented tool rows with input previews + durations, streamed
  thinking text, and query rows with row counts. Expanded while
  streaming, auto-collapses when the run settles. Exported standalone as
  `ReasoningTrace` + `buildTraceSteps`/`aggregateLlmStats`.
- **Interactive charts in the Ask dock** — `AnswerChart` renders
  `chart_rendered` blocks with **ECharts** (the same library the main
  web-app uses) when the host app has it installed: axis/item tooltips,
  hover, legend, resize. `echarts` is an optional peer (dynamic import);
  bundles without it fall back to the dependency-free SVG render. Table
  type always uses the SVG/HTML table.
- **Native charts in the Ask dock** — `chart_rendered` blocks from the
  analytics pipeline render as dependency-free SVG (bar/line/pie, table
  fallback) via the exported `AnswerChart`; the duplicate QUERY artifact
  block is gone from the dock (the trace + chart carry that info).
- **API-backed chat history** — the Ask dock's History now lists the
  viewer's persistent threads from the bundle-gated
  `GET /api/projects/:id/threads`, merged with the richer in-session
  conversations. Opening a server thread fetches
  `GET /api/projects/:id/threads/:tid` and rebuilds the transcript (trace,
  charts, answer) by replaying the thread's persisted run events through
  the same processor the live stream uses; follow-ups resume the thread.
  Exported: `useThreadHistory`, `fetchThreadTranscript`. Requires an oxy
  server that stamps `user_id` on bundle threads (same release); older
  servers fall back to session-only history.
- **New chat + history in the Ask dock header** — a `＋` action starts a
  fresh conversation (new server thread) and a clock action opens
  session-scoped history: chats started in this dock session, each
  restorable (follow-ups resume its server thread via the SSE resume).
  Bundles have no list-threads endpoint, so history is per-session, not
  persisted across reloads.
- **Ask Oxygen dock** in the shell: when the app manifest binds an agent
  (`ask.agent`), the top bar shows the Ask Oxygen button (⌘K/Ctrl+K
  toggles) and a right-side chat dock opens as a flex sibling —
  compacting the app, not covering it. Multi-turn over `useAgentRun`
  (follow-ups reuse the thread), suggested-question chips from
  `ask.suggestedQuestions`, streamed answers with SQL artifacts, and an
  "open in Oxygen" header link to the product Chat surface. Also
  exported standalone as `AskDock`.
- The shell rail's bottom cluster shows a **Settings** entry linking to
  the product's Unified Settings Dialog (via the SPA's new
  `?settings=<section>` deep link, returned as `links.settings` by
  shell-context; hidden on servers that don't send it).

### Fixed

- `OxyAnswer` / `OxyChat` follow the host's design tokens when rendered
  inside the shell scope (dark mode included) — hardcoded light-theme
  colors remain only as fallbacks for standalone bundles. The spinner's
  `oxy-spin` keyframes are now actually defined (injected once), so it
  spins.

### Changed

- New runtime dependency: `@radix-ui/react-tooltip` (rail tooltips).
- New optional peer: `react-dom` (only needed by the shell's tooltip
  portal; data-only consumers are unaffected).

## [2.3.0] - 2026-07-20

### Added

- **Customer-app email sending** (oxy-internal `feat/customer-app-email-send`) —
  Oxy Functions can send email via `ctx.email.send({ to, subject, html|text, ... })`,
  backed by AWS SES. The **platform controls the `from` address**; the function
  sets `replyTo` only. Gated by a new fail-closed `email: { send: true }`
  capability on `OxyAppFunctionManifest`.
- **`@oxy-hq/sdk/email`** — a new subpath export shipping
  `render(Component, props)` (preact-render-to-string) so functions can author
  email bodies as **preact** components and render them to HTML inside the
  Functions isolate. `preact` / `preact-render-to-string` are optional peer
  deps, so the main SDK bundle is unaffected. (React Email / react-dom can't run
  in the isolate: its node build needs `node:stream`, its browser build needs
  Web Streams the isolate lacks.)
- **`OxyFunctionContext`** — the server-side function `ctx` is now typed
  (`user`, `env`, `log`, `query`, `queryStream`, `fetch`, `warehouse`, `secrets`,
  `semantic`, `airway`, `email`), exported from the custom-app entry.

## [2.2.0] - 2026-07-09

Publishes the custom-app **Oxy Functions** platform and the **metric-tree /
anomalies** clients that accumulated on `main` since 2.1.0. All additive — no
public export was removed or renamed.

### Added

- **Oxy Functions** (oxy-internal #2521) — `useFunction(name)` for invoking
  server-side TypeScript handlers shipped in a bundle's `functions/` dir, and the
  `functions` block on the app manifest (`route`, `timeoutSeconds`, `cache`,
  `destinations`).
- **Scheduled functions + secret writes** (#2685) — `schedule` (cron) +
  `timezone`, `airwayStep`, and `secrets: { write }` on `OxyAppFunctionManifest`,
  each with manifest validation. A function can now run on a cron schedule and
  persist app-scoped secrets via `ctx.secrets.set`.
- **Metric tree + anomalies** (#2407) — `MetricTreeClient` and `AnomaliesClient`
  and their result types (metric nodes/edges, driver attribution, anomaly
  list/scan).
- **Result caching + function SSE** (#2634) — client-side query-result cache
  (dedup + TTL) and the streaming transport for function invocations.

## [2.1.0] - 2026-06-08

Adds engineer-tagged usage events to the SDK so a bundle can record
which features its users actually exercise. Pairs with the per-app
**Activity** tab in the Oxy admin UI (oxy-internal #2465 / §13 of
`internal-docs/customer-apps.md`).

### Added

- `useTrackEvent()` — fire-and-forget hook returning
  `(name: string, payload?: object) => void`. Batches every 1s and
  flushes on `pagehide` via `sendBeacon` so a click that fires
  immediately before a navigation isn't lost. Server-validated
  `event_name` regex (`^[a-z][a-z0-9-]{0,63}$`) + 4 KiB payload cap
  + 60-events-per-minute rate limit per (user, app).

  ```tsx
  import { useTrackEvent } from "@oxy-hq/sdk";

  const track = useTrackEvent();
  <button
    onClick={() => {
      track("export-clicked", { format: "csv", rowCount });
      doExport();
    }}
  >Export</button>
  ```

### Notes

- View events (page loads) are recorded automatically by the oxy
  backend on every HTML serve — no SDK code required. The SDK hook
  is only for engineer-tagged interactions inside the bundle.
- Dev-mode caveat: `sendBeacon` carries cookies but bypasses the
  `OxyAppProvider` fetcher wrapper, so the `OXY_TOKEN` bearer
  injected by the vite-plugin proxy in cross-origin `pnpm dev` is
  missing on these requests. Cookie-served prod is unaffected.

## [2.0.0] - 2026-05-29

Complete rewrite: `@oxy-hq/sdk` is now a **React-only, customer-app-only**
SDK. A bundle wraps its tree in `<OxyAppProvider>` and reads from its linked
oxy project through hooks; identity is resolved from `oxy-app.json` +
`window.__OXY_APP__` (injected by oxy at serve time), and requests are
authenticated by the session cookie (same-origin) or a bearer token
(cross-origin dev).

### Added

- `OxyAppProvider` — resolves app identity and provides it via context.
- Hooks: `useQuery` (inline SQL), `useSemanticQuery` (semantic layer),
  `useAgentRun` (agent chat over SSE), `useProcedureRun` (long-running
  procedures, beta).
- Drop-in components: `<OxyChat>` and `<OxyAnswer>` (markdown + SQL
  artifacts; URL-scheme allowlist guards against `javascript:` injection).
- `OxyApiError` structured error envelope.
- Pairs with `@oxy-hq/vite-plugin` (base path, manifest copy, dev shim) and
  `create-oxy-app` scaffolding.

### Removed (BREAKING)

- The entire v1 stack: `OxyClient` / `OxySDK` / `OxyProvider`, the
  Parquet/DuckDB-WASM reader, and postMessage-based auth. Apps now talk to
  `/api/projects/:id/*` exclusively.
- `listApps` / `getAppData` / `runApp` / `getDisplays` / `getFile` /
  `getFileUrl`.

## [0.1.0] - 2025-01-01

### Added

- Initial release of the Oxy TypeScript SDK
- Core `OxyClient` with methods for app data fetching
- Configuration management with environment variable support
- Parquet file reading with DuckDB-WASM integration
- `ParquetReader` class for SQL queries on Parquet data
- Helper functions for quick Parquet data access
- Full TypeScript type definitions
- Comprehensive examples for Node.js, React, and v0 integration
- Documentation and API reference

### Features

- `listApps()` - List all apps in a project
- `getAppData()` - Fetch app data with caching
- `runApp()` - Run app and get fresh data
- `getDisplays()` - Get display configurations
- `getFile()` - Fetch files from state directory
- `getFileUrl()` - Get direct file URLs
- Parquet reading and SQL querying capabilities
- Support for both CommonJS and ES modules
- Browser and Node.js compatibility
---
name: oxy-custom-app-testing
description: >-
  Use every time you build, change, fix or review an Oxy custom app (an
  oxy-app.json bundle, its React pages or its Oxy Functions), before you say
  the change works, open a pull request, or hand a sandbox build to a person
  to promote. It is the testing discipline: every feature the change touches
  gets a verdict proved end to end in a dev-<handle> sandbox of its own (it
  runs for real, it is held, it is refused, or it is captured), through
  "check": true functions, oxyc checks run, invocations held, the outbox and a
  browser check. Then a deliberate break proves each check can fail, and a
  coverage table goes in the report. Pairs with oxy-custom-apps, which holds
  the commands and the contract; this skill says what to prove with them and
  when you are done. Triggers on "custom app", "Oxy Function", "oxy-app.json",
  "test the app", "does it work", "verify", "sandbox", "dev-<handle>",
  "checks run", "ready to ship", "open a PR".
---

# Test a custom app end to end, every feature, in its own sandbox

A custom-app change is not done when it builds, when `oxyc fn dev` passes, or
when one `fn call` answers `ok`. It is done when **every feature it touches
has a verdict, proved on the real host in a sandbox of its own**, and the
proof can fail.

`oxyc fn dev` and `createTestContext` run on Node with in-memory stubs: no
isolate limits, no host policy, no real `ctx.oltp`, storage or outbox. They
are the unit layer. A sandbox runs your build in the same isolate, under the
same rules, as production, so "works in the sandbox" means it works. The
commands are in the **oxy-custom-apps** skill (its "Sandboxes" section,
`references/sandbox-agent-loop.md` and `references/environment-branches.md`).
This skill is what to prove with them.

## The rule

For every feature the change touches, the report names one verdict and the
evidence for it:

| Verdict | Means | Evidence |
| --- | --- | --- |
| **runs** | The call happened for real in the sandbox's own home and gave the right answer | a `"check": true` function asserts the answer; `invocations held` for that run is empty |
| **held** | Outside production the write is recorded, not performed, by design | `invocations held` lists the op; the check expects it |
| **captured** | A message was kept, not sent | `oxyc env outbox` shows it, with the right recipient and text |
| **refused** | The platform refuses it outside production, by design | the check expects the refusal's error |
| **not testable here** | Nothing in a sandbox can show it | the reason, and what you checked instead |

A mail function is **runs** when a test delivery in a sandbox started it and you read
its effect back (the stored record, the file it wrote). Mail from outside, which
reaches the same pipeline by SES and a queue, is **not testable here**: no agent can send it. A test delivery goes
through the sender policy: a From address outside the org, `allowFrom` and the senders added for that environment on the console's Mail page is **held**
(its verdicts are `not_checked`, which passes the DMARC step), and `oxyc mail release`
delivers it without the policy (except mail held as `paused`, whose first release runs the policy and may hold it again). A mail run counts as the sandbox's activity. A mail function
is not callable over HTTP unless it sets `route: true`, so a browser call to its `/fn/<name>`
route is **refused** by design; one that sets `route: true` must check
`ctx.user.kind === "system"`, and its test should post a forged mail as a user and expect it ignored.

"I didn't get to it" is not a verdict. Neither is a check that passed without
running the feature.

## The loop

1. **List the features first.** Before writing code, write the table you will
   hand back: one row per function, per `ctx.*` power it calls, per page or
   card a person sees, per schedule, webhook and mail function. Mark the verdict you
   *expect* for each. The table decides which planes the sandbox needs.
2. **Unit layer, fast.** `createTestContext` tests for the function logic,
   and `oxyc fn dev <fn> --watch` while you write it. `oxyc demo --press` then
   presses everything in the whole app on made-up data and says what does not
   work, and `oxyc demo --shots <folder>` pictures its screens. Keep them; they
   are not the proof: the rows are made up, and nothing leaves the machine.
3. **A sandbox shaped for the table.** One sandbox per task, named after it
   (`dev-<short-task>`, at most 12 characters). Create it with the planes the
   rows need. Isolate what you test; leave the rest at its default:

   | The table has | Create or update with |
   | --- | --- |
   | `ctx.oltp` records or a migration | `--plane oltp=branch` (production's rows) or `oltp=empty` (structure only) |
   | Airhouse facts written then read back | `--plane airhouse=branch` |
   | Email or notify | `--plane messages=capture` |
   | Secrets the app sets or needs | `--plane secrets=empty`, then `env secret set` exactly what it needs |
   | Files | `--plane storage=empty` when "no files yet" matters |
   | A third-party write | `--fetch-host <provider sandbox host>` (staff set this; ask) |
   | An automation the page starts | `--plane workspace-actions=preview` |
   | Several of these | `--preset full` |

   With `oltp=branch|empty`, poll `oxyc env show … --json` until
   `oltp_branch.status` is `ready` before the first call. Poll the field,
   with a deadline; never sleep a fixed time.
4. **Make each row a check.** Write `"check": true` functions (or extend the
   app's own) that exercise each row and **assert the answer**, not just that
   nothing threw: read back what you wrote, compare counts, and expect the
   hold or refusal where the table says so. One check that runs every step in
   order and stops at the first failure, naming it, is the simplest shape. A
   step that reads what an *earlier* run wrote (a secret, a cursor) needs two
   runs: the first must fail on exactly that step and the second must pass.
5. **Publish and prove.** `oxyc publish --app-env dev-x`, then
   `oxyc checks run … --app-env dev-x --json`. For each check, read
   `invocations held <invocationId>`: empty for every **runs** row, the
   expected ops for every **held** row. Read `env outbox` for **captured**
   rows. Call anything the checks don't with `oxyc fn call`, and a scheduled
   function once with `oxyc fn run … --as-schedule`.
6. **The page.** `oxyc checks run … --browser --expect-selector '<css>'`, then
   click through what you changed behind `oxyc proxy --app … --app-env dev-x`
   with a browser tool, taking screenshots. A card fed by the deployment's
   `/api` (an SDK `useQuery` or semantic query) renders empty under a sandbox
   agent token: mark it **not testable here** and say a person should open the
   sandbox's `url`, or feed it through a function. What it looks like with data in
   it, `oxyc demo --shots <folder>` shows on made-up rows. Which numbers your change
   moves, on every screen, `oxyc compare` says against `origin/main`.
7. **Break it on purpose.** For each check you added, make one change that
   should fail it (a wrong expected value, a write the sandbox holds, a step
   removed) and confirm it fails with the right message. Then undo it. A
   check you never saw fail proves nothing.
8. **Hand back the table**, filled in, with the sandbox, build id, each
   check's `passed`, every held write (`op`, `plane`, `note`) and the
   screenshots. Then clean up as the sandbox loop in oxy-custom-apps ends:
   delete the sandbox, then revoke the token, unless a person needs to look
   at it.

Iterate from step 5: each publish is a new build and the sandbox serves the
newest.

## What each power gives in a sandbox

Assert the verdict the platform gives, not the one you hoped for:

| Power | Default in a sandbox | To make it **runs** |
| --- | --- | --- |
| `ctx.query`, `ctx.warehouse.query`, `ctx.semantic.query` | runs, reading production | already runs; assert the rows |
| `ctx.warehouse` writes (`exec`, `insert`, `upsert`) | **held** | `--destination <db>=<mapped>`, or the manifest's `nonProduction.destinations` (shared by every non-production environment, so prefer `--destination`) |
| `ctx.oltp`, `ctx.tx` on OLTP | runs, in the app's schema on the org's staging branch | `oltp=branch` for a copy of production's rows of its own |
| `ctx.airhouse` | writes run to a sibling schema; reads see production | `airhouse=branch` to read your own writes back |
| `ctx.storage` | runs, in the sandbox's own files; a read falls back to production's file of the same key | `storage=empty` to see only its own; a presigned upload works only to a public HTTPS store |
| `ctx.llm.complete` | runs for real on the workspace's model and **spends real tokens** (counted in the app's Model calls; an admin's pause refuses it, `LlmPaused`). A `document` or `image` block reads the sandbox's own file, falling back to production's | already runs; keep the prompt small, assert the shape of `json`, never the wording; a `storageKey` the sandbox lacks is `LlmBadRequest` |
| `ctx.apps.call`, `ctx.apps.send` | runs the other app in the **same** sandbox name, never its production: without a build there, `AppCallNotDeployed`. Files sent with it are copied into the other app's sandbox files | publish the other app to the same `dev-<handle>`, then assert what it stored and `ctx.caller.files` |
| `ctx.secrets.set`, `ctx.env` | runs, in the sandbox's own path (reads fall back to staging's, then production's `shared` keys) | `secrets=empty` to prove the app needs nothing it was not given |
| `ctx.email.send`, `ctx.notify` | sent to the caller only | `messages=capture` and read `env outbox` (**captured**) |
| a mutating `ctx.fetch` | **held** | `--fetch-host` for a registered provider sandbox |
| `ctx.airway.run` | **refused** | never outside production: assert the refusal |
| an automation or agent ask from the page | **held** | `workspace-actions=preview` runs an automation as a dry run |
| schedules | off | `oxyc fn run … --as-schedule` runs it once; turning them on is a staff step |
| a function's `access: "admin"`, or any role-dependent branch | your sandbox caller is an admin, so it passes | `oxyc fn call <app> <fn> --app-env dev-x --as member` runs that one call as a member (**refused** with `403 FunctionAccessDenied` for a gated function, or `ctx.user.appRole === "member"` in the run); assert both the admin and the member answer. Only `dev-<handle>` honours it, and it only lowers |
| a webhook | reaches the sandbox on its own route | set the sandbox's own `secretVar` value with `env secret set`, then send to `/api/webhooks/apps-env/dev-x/<org>/<app>/<fn>` |
| a mail function | only a test delivery reaches it from here (mail from outside takes the same pipeline but cannot be sent by an agent); a paused app holds outside mail with reason `paused`, and an environment holds at most 500 held messages | `oxyc mail deliver <app> --file message.eml --app-env dev-x`, then read the run's effect back; held mail shows in `oxyc mail held`; the input's keys are full storage keys. Each `mail deliver` is a new message; make the function throw once to see the retry (3 attempts by default) and check it wrote its record once. The app console's Mail page lists every message with its run and error |

A held call throws in the function. A step that writes and then reads back
stops at its first held op, so expect the **first** op it calls, not a later
one.

A new app has no OLTP writer yet. Until staff run `oxyc oltp provision --org
<org> --writer app:<app slug>` and you run `oxyc env reset <app> <env> --plane
oltp`, no sandbox can serve `ctx.oltp`: every call is **refused** with "has no
writer for this app yet", even while `env show` says the branch is `ready`.

## Before a person opens it

A table full of **runs** says that every feature works. It does not say that
somebody can do their job with them. When the change touches what a person sees,
have an AI try, on made-up data and without a sandbox:

```bash
oxyc first-user --job "<who it is, and what has to get done this week>" --json
```

It takes about five minutes and the plan of whoever is signed in to Claude Code
(about $2.60 at list price, two runs), so run it once for a finished change, not in
a loop. Read `faults` first: calls that failed in the app's own code, with the file.
They need no second look. Then open the picture of each of the `points`
(`said[].seen[].picture`) before you act on it: the AI is not the customer, and a
point can come from the made-up rows. Hand the points back under the table, each with
what you did about it or why not.

## Rules

- **No feature without a row, no row without evidence.** If the table has a
  row you could not prove, the change is not verified: say which row and why.
- **Assert on exit codes and JSON fields** (`passed`, `held[]`,
  `oltp_branch.status`, `environment`), never on stderr text.
- **A held write is a result, not a bug.** Don't edit `nonProduction` or open
  planes to make a check green unless the row is about that write.
- **Never test on production** or with another person's credential. Use the
  sandbox agent token `oxy-custom-apps` describes; what it cannot reach is a
  person's step.
- **One sandbox per task**, cleaned up when done. A sandbox with its own OLTP
  branch counts against the org's branch limit.
- **Keep the checks.** The `"check": true` functions you wrote are the app's
  regression suite: every build that reaches staging runs them.

## What to hand back

```
Sandbox dev-x (preset full), build 3f9c…, deployment dev

| Feature                         | Verdict   | Evidence                                         |
| ------------------------------- | --------- | ------------------------------------------------ |
| submit-order writes the order   | runs      | check `orders` passed; held: none                |
| order confirmation email        | captured  | env outbox: 1 message to the caller, subject ok  |
| sync to accounting (ctx.fetch)  | held      | held: fetch POST api.example.com (expected)      |
| nightly-rollup schedule         | runs      | fn run --as-schedule ok, 42 rows                 |
| Orders card on the home page    | not here  | fed by useQuery (/api 404 to the token); needs a person |
| each check fails when broken    | yes       | wrong total → `orders` failed: "expected 3, got 2" |

Cleanup: sandbox deleted, token revoked.
```

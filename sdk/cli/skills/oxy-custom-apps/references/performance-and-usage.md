# Performance and usage

Two halves: what you keep in your own code (the guardrails), and what Oxy does
for every published app without any (load speed and usage tracking).

## Performance guardrails

Any app that ships an Oxy Function or drives a batch of them should keep these —
cheap up front, hard to retrofit.

**In an Oxy Function — count the round-trips.** Each isolate run is stateless and
pays a fresh network hop per `ctx.query` / `ctx.warehouse.*`, so serial *dependent*
calls dominate latency.
- Run independent data-plane calls with `Promise.all`, not sequential `await`
  (e.g. resolve reference data **and** provision tables concurrently — only the
  final step needs both).
- Fold a check into a query that already runs: a duplicate/existence guard is a
  scalar subquery on the main `SELECT`, not a second round-trip.
- `Promise.all` idempotent DDL (`CREATE TABLE IF NOT EXISTS`); better, keep
  provisioning off the hot path if a migration can own it.
- A "cheap" extra `ctx.query`/`ctx.log` is N× the cost across N invocations.

**Driving many function calls from the UI (bulk actions) — don't go serial.**
- Independent calls run with **bounded concurrency** (~3–4) via a worker-pool over a
  queue, not one-at-a-time — turns an O(N) wall-clock batch into a few waves.
- If the calls share mutable server state that races under concurrency (a rotating
  token, a lazily-created table), the best fix is to **remove the shared mutation**
  (e.g. a single-writer scheduled refresher owns the token; requests only read).
  When you can't, warm the state with one call first, then fan out.
- Don't refetch derived state (a status ledger) after *every* item — the progress UI
  is the live feedback; **throttle** the refetch (~1/s) and flush once at the end.
- Guard `setState` after the component may have unmounted mid-batch (`mounted` ref).

**Trust the server, not the client body.** Environment / tenant / which-secret
selection is derived server-side (a function secret, a server-side mapping table,
the authed identity), never from the request body — validate or override anything
the client sends that picks a target.

**Reuse the SDK's data-plane caching.** `useQuery` already dedups concurrent identical
queries and short-caches results — don't hand-roll a fetch that bypasses it. Mark
read-only functions `cache: { ttlSeconds }` in the manifest; **never** cache a
side-effecting one (it silently drops writes). `idempotencyKey` = a fresh UUID
per ATTEMPT (click), never a stable per-subject key: the server stores each
key's response indefinitely and replays it WITHOUT running the function, so a
`store:period` key silently breaks any post → compensate (delete) → post-again
cycle — the second post "succeeds" with the stale response and writes nothing.
The key shields one request from transport duplication; cross-attempt dedup
belongs in the function itself (a server-side guard over real state, e.g. a
posted-ledger row the compensating action clears).

**Watch-outs when optimizing (each surfaced in review):**
- **Clear UI running-state in `finally`.** An async batch driver must reset its
  `running`/loading flag (and do its final refetch) in a `finally`, not after the
  `await` — a stray throw otherwise leaves the bar stuck at "…" with the button
  disabled.
- **Parallelizing can move a side effect ahead of a gate.** Running an independent
  side-effecting call concurrently with a validation query means it can now fire
  even when validation would reject. Fine if the side effect is benign — just know
  you traded the ordering for the latency.
- **Additive migration for a scoped guard → backfill legacy rows to their TRUE value,
  not a constant.** When a dedup/uniqueness guard starts keying on a new column,
  `ADD COLUMN … DEFAULT <constant>` silently defeats the guard for pre-existing rows.
  Derive the real value from an existing column (e.g. a DocNumber prefix) so old rows
  stay correctly scoped.

## Load speed & usage tracking (automatic — know what you get, and the opt-outs)

**You do not wire load performance; Oxy does it at publish and serve time.**
Every published app gets, with no bundle code:

- **Preload hints.** At publish, Oxy parses your built `index.html` and emits
  `Link: rel=preload`/`modulepreload` on the shell, so the browser fetches your entry
  chunks while the HTML is still in flight. This is why the **base-path wiring in
  [rule 3](../SKILL.md#three-rules) is load-bearing twice over**: a bundle whose
  entry `<script>`/`<link>` tags are real, hashed, same-origin assets (what
  `@oxy-hq/vite-plugin` produces) gets hinted; one that inlines everything into a
  single HTML file has nothing to hint, which is fine but flat.
- **A service worker** (`__oxy/sw.js`) that precaches those entry assets and serves
  content-hashed files cache-first — a repeat load is near-instant and works offline.
- **Usage instrumentation** — SPA pageviews, Core Web Vitals, engagement time, and
  uncaught-error counts, posted to `__oxy/beacon` and shown on the app's Activity tab.
  This is *in addition to* `useTrackEvent` (your own named events), which is unaffected.

**The two opt-outs, in `oxy-app.json` (both default on — omit to keep them):**

```jsonc
{ "schemaVersion": 2, "slug": "…",
  "performance": { "serviceWorker": false },  // ships its own SW, or must never cache
  "analytics": false }                         // silences the platform's client events only
```

Typed as `OxyAppManifest["performance"]` / `["analytics"]` in `@oxy-hq/sdk`. `analytics:
false` stops only the *client* runtime — Oxy still records one view row per navigation
server-side, so the Activity tab never goes dark. Reach for these rarely: the defaults are
the fast, observable path.

### Session replay (opt-in): `insights`

Oxy staff watch recorded sessions in the admin console (**Sessions**): the screen
as the person saw it, with their screen changes, errors and failed requests marked
on the timeline. No page your customer's own people open shows them, so in
anything you write for a customer, say Oxy staff watch them. It is **off unless
the app asks**, and `analytics: false` turns it off too:

```jsonc
{ "insights": {
    "replay": true,
    "mask": [".sales-total", "[data-staff-name]"],  // text → "*"
    "block": [".id-photo"] } }                      // element left out entirely
```

- **Every input value is masked, whatever its type** (hidden and file inputs
  too); passwords are never captured. For a **radio or checkbox**, which one is
  checked stays visible in the replay; its value does not. Page *text* is
  recorded as shown unless marked, so before turning replay on, mark what is
  sensitive: list selectors above, or put `data-oxy-mask` / `data-oxy-block` (or
  the `oxy-mask` / `oxy-block` classes) on the element. Text in a
  `contenteditable` is masked too. Masking runs in the browser.
- **Inside a masked element only the layout survives.** Its text becomes `*`,
  and its attributes are blanked except structural ones (`id`, `class`, `style`,
  `role`, sizes, `data-oxy-*`, SVG drawing): `title`, `alt`, `aria-*`,
  `data-*`, a button's `value` and an image's `src` go, a `style` loses its
  `url(...)`s (the rest of it is kept), and a link or an embedded frame keeps
  only its scheme (`tel:`). So an image inside a masked element plays back blank.
- **Selectors** may use a child combinator (`#cash > .amount`). Up to 32 per
  list, 200 characters each; one holding `<`, a brace, `;` or a line break (or
  a list written as one string) is **dropped at publish**, and `oxyc publish`
  prints a warning naming the key, the selector and why (up to 10 per key, then
  one counting the rest; those past the 32nd share one): fix it and publish
  again. One the browser cannot parse is skipped in the page without a word.
  Either way, what it meant to hide is then recorded.
- Requests are recorded as method, path (no query string), status and duration —
  never headers or bodies. A request your code aborts within 10 s of starting it
  (a superseded search) is recorded as cancelled, not as a failure; one aborted
  later is a failure.
- **Clicks are named by element, never text**: `data-oxy-click="…"` if you put
  one on a control, else its test id or `id` (record numbers and UUIDs inside
  it read as `*`), else its tag, two classes and place among like siblings. Put
  `data-oxy-click` on the controls whose clicks matter (a keypad's keys, a
  card's actions) and the heatmap's element list names them the same in every
  session. Only a person's clicks count: a script's `element.click()` is not
  recorded, and a label's tap counts once.
- The recorder loads after the page's `load` event from `__oxy/replay.js` and sends a
  chunk every 5 s to `__oxy/replay` (it rests while the page is hidden); it
  never runs for an app that did not turn it on.
- Recordings are kept **30 days**. A person's recordings in one app are deleted
  from the staff console (Sessions → "Delete this person's recordings"), so a
  customer's erasure request goes to Oxy staff.
- The request's **IP address** is kept with each recording (the same 30 days, removed
  by the same delete).
- **Tag a session** so its list can be filtered to it, e.g. by store or role:
  `tagSession({ store: "7", role: "manager" })` from `@oxy-hq/sdk`. Keys are letters,
  digits and `_ . : -`; values are text, numbers or booleans of up to 100 characters;
  20 at most. Tags are shown beside the recording, so never put anything
  sensitive in one. Without replay on, `tagSession` does nothing that leaves the page.
- **Forms** are measured from the same recording: each field's time, whether it was
  left empty or revisited, and where people gave up (never what was typed). A field is
  named by `data-oxy-field`, else its test id, `name`, `aria-label`, label, `id` or
  placeholder (an id React's `useId` made up is skipped; inside a masked element only
  `data-oxy-field`, test id, `name` or `id`), and a form by `data-oxy-form` on its
  `<form>`, else the same. Name the fields of a checklist or log when their markup does
  not. A field left while the phone locks and picked up again is one visit.
- **Say when a form is saved.** "Finished" and "gave up here" need a submit. A
  screen that saves with a button and no `<form>` submit has none, and the console
  then says "No submit signal on this screen" instead of a finish rate. Call
  `formDone` when the entry is saved:

  ```ts
  // No SDK helper yet, and the SDK's `window.oxyReplay` type lacks it: cast.
  const replay = (window as { oxyReplay?: { formDone?: (form?: string) => void } }).oxyReplay;
  replay?.formDone?.(); // after the save succeeds
  ```

  With no name it counts for the form of the field still focused, else for the
  screen's fields that sit in no `<form>`, which is what a screen without a
  `<form>` needs. Pass a name only to match a `<form>`'s own name
  (`data-oxy-form`, …): a name no field's form carries finishes no form, and the
  screen then reads 0 % finished. It does nothing without replay on, or before
  the recorder has loaded.
- **Screens.** Heatmaps, forms, the screen filter and survey triggers group by screen:
  the path, query dropped (and `/a/<slug>/` on an org subdomain, so a screen is the
  same on either host). An app that switches screens with a query parameter
  (`?module=tasks`) names it, or every module reads as `/`:
  `"insights": { "screenParams": ["module"] }` (up to 5). Other parameters are still
  dropped, so ids never split a screen.

The same recording gives the console **heatmaps** (taps and scroll depth per screen,
split phone / tablet / desk; taps on a fixed bar are counted beside the map, not
drawn on it), a **live** list of who is in the app (about 20 s behind; someone who
has changed nothing for a minute is shown idle, for up to 15 minutes; a tab in the
background is left out), session lengths that leave out the time the app was hidden,
and session notes and a digest written by the workspace's own model.

### In-app surveys: `insights.surveys`

```jsonc
{ "insights": { "surveys": [{
    "id": "checklist-ease",
    "trigger": { "screen": "/checklists", "delaySeconds": 5 },
    "questions": [
      { "id": "ease", "type": "stars", "prompt": "How easy was today's checklist?" },
      { "id": "why", "type": "text", "prompt": "What made it hard?",
        "showIf": { "question": "ease", "atMost": 3 } } ] }] } }
```

- Types: `nps` (0–10), `stars` (1–5), `thumbs`, `choice` (2–8 `options`), `text`.
  Up to 10 surveys, 8 questions each; one that breaks a rule is **dropped at publish**
  (logged), never a failed publish.
- `trigger.screen` is a path prefix; with `screenParams` it can name one, e.g.
  `"/?module=tasks"`. The delay counts from arriving on the screen; a URL rewrite that
  stays on it does not restart it.
- Oxy shows it on its trigger screen after the delay, once per person unless
  `"once": false`, on a `"sample"` share of visits; or open it yourself with
  `window.oxySurvey.show("checklist-ease")`. Surveys show even with `analytics: false`.
- **A feedback button for free:** mark one survey `"menu": true` (give it no `trigger`)
  and `<OxyShell>` offers it as **Send feedback** (or the survey's `title`) at the foot
  of the rail and in the phone menu; it opens every time it is picked, whatever `once`
  says. Outside the shell, call `window.oxySurvey?.open("feedback")` from your own button.
- Keep surveys off crew/kiosk screens unless that is the point: the card sits at the
  bottom right, over the app.
- Answers (text as typed, up to 1,000 characters) land in the app's usage events as
  `oxy-survey` and on the console's **Feedback** page, linked to the session when
  replay is on.

### A tab left open across a publish (automatic — and what it can cost you)

Oxy's injected runtime also watches for a newer build. Every app gets this with no bundle
code, so an app that keeps work in memory has to know about it:

- **It notices a publish within ~5 minutes.** A visible tab polls `__oxy/build`, and checks
  again when it comes back to the foreground or online. When the live build differs, it
  fires a cancelable `oxy:update-available` event on `window`.
- **A broken lazy chunk after a publish reloads the page — in every mode except the
  platform's `off`.** A route the tab never opened asks for a chunk the new build no
  longer has; rather than white-screen, the runtime checks `__oxy/build` and, if the
  build moved, reloads onto it. That reload **discards in-memory state** unless the app
  holds `useBusyWhile` / `holdUpdates`, an input is focused, or it cancels the
  `oxy:chunk-stale` event.
- **Whether a tab reloads by itself is `performance.autoUpdate`.** The platform default is
  set by the operator (announce only, today). Set it per app:

```jsonc
{ "performance": { "autoUpdate": true } }   // reload at a safe moment: a navigation,
                                            // 2 idle minutes with nothing focused, or a
                                            // return after 10+ minutes away
{ "performance": { "autoUpdate": false } }  // never reload by itself; offer it with useAppUpdate
{ "performance": { "autoUpdate": "prompt" } } // shell shows "Update ready"; reloads at the
                                              // next safe moment if nobody taps it in 24 h
```

**The rule: wrap unsaved in-memory work.** A checklist half filled, a form not yet saved,
a write in flight — hold updates while it is dirty, and the runtime will not reload under
it (a held token older than 12 h is ignored, so a leak cannot pin a tab forever):

```tsx
import { useAppUpdate, useBusyWhile } from "@oxy-hq/sdk";

useBusyWhile(isDirty, "checklist not saved");   // or: const release = holdUpdates("…")

const { available, apply } = useAppUpdate();    // offer the update in your own UI
{available && <button onClick={() => apply()}>Update now</button>}
```

`useFunction` already holds updates for the life of each call. `UpdatePill` (from
`@oxy-hq/sdk/shell`) is the ready-made "Update ready" chip; `useKioskIdle` signs a kiosk
out after the device's idle timeout, which is also a full reload onto the live build.
An app's own `beforeunload` "leave this page?" prompt still applies. When the viewer
chooses to stay, the runtime does not reload onto that build by itself again, but
`apply()` and the chip still work.

**Three gotchas that read as bugs:**
- **`oxy-` is a reserved event-name prefix.** `useTrackEvent("oxy-…")` is refused with a
  400 — that namespace is the platform's own instrumentation. Name your events anything
  else. (It is a collision guard, not a security boundary: the beacon rides your app's own
  auth gate, so it is *your* rows that are protected from accidental merging, not made
  unforgeable.)
- **A prefetch is not a view.** A launcher may warm an app on hover; Oxy checks
  `Sec-Purpose`/`Purpose`/`X-moz` and does not record a view or start a session for a
  speculative load. So a hovered-but-never-opened app shows no phantom traffic.
- **A monitor is not a visitor.** The platform's uptime monitor (a service token,
  `oxysvc_…`) loads your app every few minutes. Its loads count toward the app's
  availability, but not as views or people on the Activity tab, the apps list or
  the weekly usage report, including rows written before it was left out. A sudden
  drop in views on a quiet app is the monitor leaving the count, not people leaving.

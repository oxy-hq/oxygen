# Admin panel conventions

Everything under `src/pages/admin/` is an operator surface: dense, scannable, read
by people who keep many rows on screen at once. It is deliberately smaller and
tighter than the customer-facing product.

## The kit — build a page out of these, not out of divs

Six primitives carry every page. A new page that needs a seventh is a signal to
extend the kit, not to hand-roll beside it. They live in `components/`.

| Use | For | Replaces |
| --- | --- | -------- |
| `AdminPage` | the page frame: width, padding, rhythm, `<h1>`, description, actions | the `mx-auto max-w-… p-6 …` wrapper and its header |
| `AdminAsync` | loading / failed / empty around any fetch | `isLoading ? <Skeleton/> : isError ? <div>Failed to load X.</div> : …` |
| `ADMIN_TONE` (`adminTone.ts`) | any colour that means a status | `text-amber-700 dark:text-amber-400` and friends |
| `adminNav.ts` | the route map: labels, groups, who may reach what | a second list of routes anywhere |
| `ColumnBrowser` (`ColumnPane`, `useRailFocus`, `PathBar`) | a Finder-style browser: tiers in a rail, the selection in a pane, the path along the bottom | a sidebar list beside a detail page, or a table you click into and back out of |
| `AdminPageBar` | a browser page's one bar: its summary line and its controls (filter, create, live) | a hand-rolled `<header className='flex h-10 … border-b'>` under the top bar |

```tsx
<AdminPage width='wide' description='What this surface is for.' data-testid='admin-compiles'>
  <AdminAsync query={compiles} noun='compiles' rows={5}
    isEmpty={(d) => d.rows.length === 0}
    empty={<AdminEmptyState icon={FileCheck} title='Nothing compiled yet.' />}>
    {(data) => <CompilesTable rows={data.rows} />}
  </AdminAsync>
</AdminPage>
```

**Do not pass `title` to `AdminPage`.** The heading comes from `adminNav.ts`, the
same source the rail label and the topbar breadcrumb read, so the three cannot
disagree — they did, for a long time ("Compile revisions" in the rail, "Compiles"
on the page, a third spelling in the topbar's own table). Pass `title` only on a
page that is *about* an entity the route can't name (an org, a user, a workspace).

**Every page has one `<h1>`, drawn or not.** A page built on `AdminPage` (or
`AdminDetailHeader`) draws its own; a column browser draws none, because its column
header already names the page to the eye. `AdminLayout` fills the gap: any component
that draws the page's `<h1>` calls `useAdminHeading()`, and while none has, the layout
renders a visually hidden one from `adminPageTitle`. The layout also sets the tab title
(`<page> · Admin`). Nine pages once had no heading and every tab read "Oxygen".

**A page's bar joins the top bar when it fits.** `AdminPageBar` portals into the top
bar's middle (which sat empty between the breadcrumb and the console's controls) and
falls back to its own 40px row when the measured fit fails: its controls never shrink,
and its summary keeps 160px. Same elements and test ids in both places. Don't add a
second row of page chrome beside it.

**Width is a role, not a measurement:** `narrow` (a form) · `default` (prose and a
card) · `wide` (a table someone scans) · `full` (a split pane). Nineteen pages once
had twelve different spellings of the same wrapper.

**Pass the whole query object**, never `const { data = [] } = useThing()`. That
default makes a failed fetch render as an empty state — a server that is down and a
server with nothing to say look identical. `AdminAsync` tells them apart, shows the
server's own message, and offers a Retry; the fifteen hand-written error blocks it
replaced offered none.

**The same rule one layer up: a source that did not answer is a third outcome**, not an
empty one. `AdminHome`'s reports shipped taking `data | undefined` and falling through to
their "all clear" sentence, so a 500 on workspace health rendered under a green tick as
"No workspace is failing its health checks" — on the page whose whole job is to answer
*does anything need me?*. They now take the query and return `okTone: "unknown"`, which
the page renders with a warning glyph and "Couldn't check …". The test that was supposed
to catch this asserted the sentence didn't match `/All \d/`, which the base sentence
satisfies while still claiming health — **it passed for the wrong reason**, which is why
the rule below about mutating before trusting is not optional.

**Never invent a status colour.** `ADMIN_TONE[tone]` gives `{ dot, text, bg, ring }`
for `ok | info | warn | danger | muted`, already correct in both themes — which is
why none of them carry a `dark:` variant. A new resource status maps onto an
existing tone; it does not get a sixth. On this surface colour means *something is
wrong*, so `info` stays in the foreground colour rather than borrowing a blue, and so
does `ok`: "Operational", "active", "done", "Ready" are ink with a solid ink dot. A
page of green rows taught the eye that colour is normal, and the one amber row had to
compete with it.

**A control that writes production never sits at reading height.** A list row states;
it does not switch. Feature flags were a live switch per row ("<flag> kill switch",
with `checked` meaning *on*), OLTP schema chips toggled analyst access on a click, and
"Promote latest 86" sat beside the fleet's filters. Each is now a read-only state plus
an explicit way in — "Change…" opening a dialog, an "Edit visibility" mode, an
overflow menu — ending in a confirm that names what will change (the flag served, the
schemas analytics gains or loses, the apps that go live).

**`RoleBadge` is the one sanctioned exception**, and the only other place a colour
may be chosen. It encodes *identity* — where authority comes from (staff amber /
org neutral / partner brand) — which is a different axis from *status*, and mapping
it onto the tones would have the users list announce that every Global Owner is a
warning. Its light/dark pairs are spelled out because the raw `--warning` and
`--info` tokens are display colours: neither clears 4.5:1 as small text on white.
Anything that is not a status and not a role badge has no business being coloured.

**A capability gate reads the map.** `itemReachable(item, standing)` is the one rule
for "may this principal see this". The console home and the ⌘K palette both filter
through it, so neither can offer a room the server will 403.

## Say less on the page: numbers first, explanations behind ⓘ

Operators read these pages every day. A paragraph under a title is read once and scrolled
past on every visit after, and a console that labelled twenty panels with the question each
answered ("Q1 — is it broken") and a sentence under each was the complaint that led to this
rule ("too much text, hard to see"). Encore's console is the reference: a page leads with a
few numbers, rows are one line, and how something is measured is one hover away.

| Use | For |
| --- | --- |
| `AdminInfo` | the ⓘ beside a title, a column or a number: what it is and how it is measured. Never a finding |
| `AdminKpiStrip` | the four to six numbers a page leads with: tiny label, hero number, one-line caption. `null` is "not measured", drawn as a dash; `quiet` fades a zero; `tone` only when something is wrong |
| `AdminCount` | a count in a table that fades at zero, so the eye lands on what exists |
| `AdminPage`'s `info` | the page's rationale, rules and caveats; `description` is one short line at most |
| `AdminEmptyState size='inline'` | one empty section of a detail page ("No direct members"): one line, not a 180px box |

- **One line under a title, at most.** Everything else goes in `info`.
- **No eyebrow above a title.** The top bar's breadcrumb says where a page sits; a second,
  uppercase copy of it above the heading is one more line to read past.
- **An empty state states the default** in one line ("No overrides. Every workspace follows
  the policy above."), not why the feature exists.
- **Consequences stay where you act.** A toggle, a form field or a confirm dialog still says
  what it changes; that text is read at the moment it matters.

The custom-app console follows this with pages (`AppConsole/consolePages.ts`): an overview
that leads with a KPI strip, then one short page per job, each at its own URL. These are
pages of one app's console, not tabs over object types, so the rule below still holds.

## A column is built for a hundred times today

Every column-browser page (Tenants, Custom apps, Compiles, Internal jobs, OLTP, Airhouse,
Observability) is a `ColumnPane` per tier, so how a column behaves at scale is
decided once, there:

- **Past `VIRTUALIZE_AT` (100) rows it draws only what is in view**
  (`@tanstack/react-virtual`). The keyboard works on indexes, so it is unchanged; the tab
  stop (the selection, or the first row) is pinned into the drawn range, and the selected
  row is scrolled to by index — inside the list only, never the rail.
- **A column the server pages says so.** Pass `total` (how many there are) and
  `onReachEnd` (load the next page), and the column asks as it nears its end and shows
  "N of M" while it holds fewer. The same footer appears when a client-side filter
  narrowed it.
- **Narrow and count on the server, never by draining.** Organizations and Custom apps
  used to fetch every page in sequence before the first paint, then filter in the
  browser. Now the server takes the search, the chip and the scope (`/admin/orgs-meta`,
  `/customer-apps?org=&q=`), counts for the summary (`/admin/orgs-meta/summary`,
  `/customer-apps/orgs`), and a deep link reads its one entity on its own. A paged list
  orders by a **total** order (`…, id`), or OFFSET repeats one row and skips another.
- **A new or migrated list page (not a column) pages through `useAdminList`**
  (`hooks/api/adminList/`) with `AdminLoadMore` under its rows and its filters in the URL
  (`useAdminListParams`); `/admin/workspaces` and the Explorer (with the org Activity
  tab) do. Every paged admin list is on the contract now; a polled view (compile history)
  reads its newest page through `fetchAdminPage` and states `next` as "+", never a
  page-size guess. The next page is always the server's `Link: rel="next"`, read only
  in `services/api/adminList.ts`.
  `adminListGuard.test.ts` fails a second `Link` parser anywhere in `src`, and an index
  page that names no kit frame (`AdminPage`, `AdminPageBar`, `AdminDetailHeader` or a
  column browser) or draws its states without `AdminAsync` / `useAdminList`, apart from
  the composite pages in its shrink-only `NO_ASYNC_BACKLOG`. A page whose index routes to
  pages of its own (`AdminAirhouseStats`) keeps them in `pages/`, and each one is held
  to the same rule.
- **A read that still returns a whole list has a cap and says when it cut**
  (`/admin/airhouse`, `/admin/oltp`, `/admin/observability/fleet`, the catalog's install
  lists: 500 rows, ordered, with a total or a `truncated` flag the page states).

**A browser is for a tier that is long.** Catalog was one: two columns of one row each
for a handful of apps, with every action a selection or two deep. It is a single page now
(what needs a fix, then a card per app); `?app=` and `?install=` still open one on its own.
Reach for `ColumnPane` when a tier will hold dozens of rows, not to match the pages beside it.

## A shared template string is not a shared column

A table built from per-row `display:grid` does **not** have columns. `max-content` and
`auto` tracks are sized from the items in *their own* grid container, so N rows each
applying the same `grid-template-columns` string resolve N different layouts. The fleet
list shipped this way and its header sat 119px off its rows; it looked fine only because
three similar-length values resolve to similar widths. It also silently voids right
alignment — a right edge that moves per row is not a column anyone can read down.

Rows usually have to stay `<a>`/`<Link>` on this surface (cmd-click, copy link address),
which rules out `<table>`. So: one grid container on the scroller, header and rows as
`grid-cols-subgrid` children of it.

**jsdom does not lay out grids, so no vitest test can catch this.** Check it in the
browser by reading back `getComputedStyle(el).gridTemplateColumns` — or the children's
`getBoundingClientRect().left` — for the header *and* every row, and asserting one
distinct result. Screenshots will not tell you; this one passed a screenshot review.

## Type scale (HARD — the two exceptions are named below)

Steps are the SDK scale in `web-app/CLAUDE.md` → Design language (`text-sm` is 13px,
`text-md` 14px). This table picks the console's roles from it.

| Role | Class |
| ---- | ----- |
| Page title (`h1`) | `text-lg font-semibold tracking-tight` (20px, via `AdminPage`) |
| Card / section heading (`h3`) | `text-md font-semibold` (14px) |
| Section label, column header | the system's eyebrow (`eyebrow` from `components/ui/reference/tokens.ts`) |
| **Body, table cells, empty states, help text** | `text-xs` (12px) |
| A count with its noun | `countOf(n, "install")` / `formatCount(n)` from `utils.ts`, never a raw `{n}` or `toLocaleString()` |
| Metric value | `text-md tabular-nums` (hero metric: `text-xl`) |

**`text-xs` is the default.** Reach for anything larger only from the table above.
`text-base` does not appear in the admin panel, and `text-lg` only as the page title — if a
size feels too small, the fix is weight or color (`font-medium`, `text-foreground` vs
`text-muted-foreground`), not points.

**No `text-2xs` / `text-3xs`.** 11px and 10px text had spread to most pages — column
counts, tags, eyebrows — below the console's own default. The system eyebrow is 12px
too (`text-ref-xs`).

**Quiet text is `text-subtle-foreground`, never an opacity.** `text-muted-foreground`
clears 4.5:1 in both themes; `opacity-60` or `text-muted-foreground/60` on top of it
measured 2.65:1, and every column browser used that fade for its trailing counts. The
fix was never the shared token: `--subtle-foreground` is the reference's own quieter
ink and still passes AA. Opacity stays for disabled controls and for icons beside text.

**Two exceptions, and only two:** a monogram glyph sized to its avatar box
(`OrgLogo`'s `lg: "size-16 text-xl"`), and a keycap in a `<kbd>` (the ⌘K hint). Both
are glyphs filling a fixed box, not type — leave them alone, and don't let a scale
sweep "fix" them.

Icons follow the text: `size-3` beside `text-xs`, `size-3.5` in a heading row.

## Long text belongs to the reader

A failure message is the most important text on the page it appears on, and it is
the one most often truncated. Wrap it (`whitespace-pre-wrap break-words`, mono) and
give it a column of its own. Workspace health used to print a 206-character
connector error into a table cell competing with three other columns, so it ran off
the right edge with no way to read the end of it — nine times over, once per
affected workspace, for a single underlying cause.

**Clamp it in a list; never cut it.** Where failures are rows (workspace health's
causes, internal jobs' failing groups, an app's dead letters), a row shows the first two
lines (`line-clamp-2`, mono), which is where a failure says what it is, and prints the
whole message on a click (`whitespace-pre-wrap break-words`). A list of five failures
printed in full was five walls to read past; a truncated one could not be finished. Both
were wrong, and the reader must always be able to reach the last character.

**Group by cause, not by row.** A platform breaks in platform-shaped ways: one
refused connection lands on every workspace that touches it. `groupByCause` in
`AdminWorkspaceHealth/` is the worked example — state the failure once, list what it
took down beneath it.

## Naming & targetability

An operator pointing at a bug should be able to name the component from the DOM.

- Every section, list, row, empty state, and stat carries a `data-testid` of the
  form **`admin-<area>-<element>`**, kebab-case
  (`admin-app-activity-visitors-empty`, `admin-app-dossier-section-functions`).
- **Key the testid off a stable id, not display copy.** `DossierSection` takes an
  `id: SectionId` for exactly this reason — the title is editable prose, the id
  is not.
- Sub-components get their own named file once a file passes ~150 lines. Four
  anonymous inner components in one 215-line file is what made `Activity`
  untargetable; it is now `Activity/components/Activity{Summary,Visitors,Events,Stat}.tsx`.
- Name a component for what it *is* on screen (`ActivityVisitors`), not for its
  position in a layout (`Section2`).

## Structure: a tab is how a surface grows four of them

`/admin/apps` was four sibling tabs — Apps, Organizations, Publish tokens, Storage —
which is four *object types* presented as four *tasks*. It is now a fleet list and a
per-app console on one route. Three rules came out of that, and they generalise:

- **A cross-cutting view is an escape hatch, and an escape hatch is routed, never a
  tab.** Storage/retention and staff-access are fleet-wide and detailed enough to want
  their own surface, so they are `/admin/apps/storage` and `/admin/apps/access`, linked
  from the fleet summary and from a console. Give one a tab and the four come back.
- **Do not replace a list with a redirect.** The first cut of this redesign made
  `/admin/apps` jump to whichever app most needed a person. It was not wrong about the
  *ordering* — that is still how the fleet sorts — but a redirect answers "which one
  thing?" while hiding "what is out there?", and it made the URL resolve differently
  depending on data. The defects being fixed belonged to *that table*, not to listing:
  `fleetColumns` derives the column set so a column this deployment cannot answer is
  absent and named once instead of `—` on every row, and `fleetFilters` offers a chip
  only when it selects a proper subset (`0 < n < total`), which is why today's fleet
  shows no chips at all. Both are pure, both are unit-tested, and both were
  mutation-tested — one mutation survived and exposed a redundant guard.
- **When you demote a surface, check what you stranded.** Moving the preview off the
  landing left `AppDetail` unreachable and 2,431 lines of `LivePreview` / `DetailToolbar`
  alive *only by their own test files* — dead code that still runs in CI and still reads
  as maintained, which is the expensive kind. A module-graph walk from `App.tsx` (resolve
  `@/` and relative imports, visit transitively, then diff against the files on disk)
  finds it in seconds; grep does not, because a parent `index.tsx` keeps a whole subtree
  looking referenced. The fix is usually a route, not a delete: demoted is not deleted,
  and a doc comment claiming "reached from here" is worth nothing until something
  actually reaches it.
- **A module walk does not catch a stranded *surface*.** Deleting the `?view=tokens` tab
  left `/admin/publish-tokens` with no link, no rail entry and no ⌘K entry — minting a CI
  token became a type-the-URL operation. The walk above is blind to it, because the route
  in `App.tsx` keeps the module alive: **reachable as a module, unreachable as a
  surface.** The rail and the palette both build from `ADMIN_NAV`, so a page that is
  deliberately absent from it (because it *was* a tab) has exactly one path, and deleting
  that tab deletes the page. After removing any tab or list that linked somewhere, check
  each static `admin/*` route for a nav entry or an inbound `to=`/`navigate(`.

  **Grep for that by hand, carefully.** A first pass of this check reported
  `/admin/tenants` as stranded; it is not. Three rail items point at it as
  ``to: `${ROUTES.ADMIN.TENANTS}?type=orgs`​`` (and `…?type=partners`, `…?type=users`),
  and a pattern looking for `to: ROUTES.ADMIN.TENANTS` matches none of them. A route can
  be reached through a template literal, a query string, a `navigate()`, or a parent
  route's `<Outlet/>`, so a negative result is a prompt to open the file, not a finding.
  Confirm a real one the way the publish-tokens case was confirmed: click it in the
  running app.

## Tests

The pure parts are unit-tested and the tests are the specification: `adminNav.test.ts`
(who reaches what, and what each page is called), `AdminAsync.test.tsx` (which of the
four states wins), `groupByCause.test.ts` (nine identical failures are one incident),
`AdminHome/findings.test.ts` (what is worth waking someone for — a verdict nobody
refreshed, a compile refused before it wrote a revision — and what is not: an idle
worker on a quiet queue, an earlier rollout's pods, an app with no traffic),
`workerLiveness.test.ts` (which silent worker is retired, not down — per Deployment),
`healthClass.test.tsx` (one health class, read the same by every surface), `fleetColumns.test.ts` (a
column nothing can answer is absent and named, never `—` per row) and
`fleetFilters.test.ts` (a chip that selects everything is not a filter). The usage
report applies the `fleetColumns` rule to its own table in
`AdminObservability/weekly/usageColumns.test.ts`.

Run them with `./node_modules/.bin/vitest run src/pages/admin`. When you change one
of these rules, **mutate the source and watch the test fail before you trust it** —
two of the bugs these files exist for were invisible to an assertion that passed for
the wrong reason.

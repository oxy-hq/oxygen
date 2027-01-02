# `@oxy-hq/cli`

`oxyc` — a `gh api`-shaped client for the Oxy HTTP API, plus the tooling that
manages customer workspace repos.

- **API client** — `api`, `routes`, `schema`, `openapi`, `login`, `whoami`, `token`, `login-link`, `tokens`, `assume`, `secrets`, `oltp`, `airhouse`
- **Experiments** — `experiments` (draft, price, register, status, interim, abort, result)
- **Feature flags** — `flags` (list, show, set, rules, eval, org)
- **Home layout** — `home` (show, get, apply, reset)
- **Customer workspaces** — `list`, `new`, `import`, `doctor`, `update`, `adopt`, `launch`
- **Your workspace's repository** — `workspace clone`
- **Custom apps** — `publish`, `init-ci`, `proxy`, `apps`
- **Before a customer sees it** — `demo`, `model check`, `compare`, `first-user`
- **Checks** — `checks run`, `checks show`
- **Sandboxes** — `env`, `fn dev`, `fn call`, `invocations`, `logs`
- **Inbound mail** — `mail` (address, deliver, held, release, discard)
- **Workspace previews** — `preview`
- **The CI compile gate** — `compile`
- **Development** — `validate`, `mcp`, `guide`, `skills`

## Install

```bash
npm install -g @oxy-hq/cli      # then: oxyc
npx @oxy-hq/cli routes          # zero-install; works for everything but `skills install`
```

From a checkout:

```bash
cd sdk/cli && pnpm install && pnpm build
node dist/main.mjs --help
pnpm link --global              # or, for `oxyc` on PATH
```

Requires `node >= 20`. `gh` (authenticated) is required for the customer
commands, `git` for the repo commands. Each is reported by name with its
install line the first time a command needs it. `--jq` needs nothing extra. It
uses `jq` when it is on PATH and an embedded copy of jq when it is not, as
`gh api -q` does.

## Quick start

```bash
oxyc login --env dev                        # browser flow (a URL + code where there is no browser); stores a token
oxyc whoami --env dev                       # verify it against the deployment

oxyc routes threads                         # find the endpoint
oxyc schema {workspace}/threads -X POST     # find the body it takes
oxyc api {workspace}/threads --md           # call it
```

## Global flags

Accepted by every command except `validate`, `guide`, `exit-codes`, `skills`
and `cache`, and those that need no deployment: `demo`, `model check`, `compare`
and `first-user`.

| Flag | Default | Meaning |
| --- | --- | --- |
| `--env <name\|url>` | `production` | deployment to target |
| `--target <url>` | — | explicit base URL; overrides `--env` |
| `--token-env <VAR>` | `OXY_TOKEN` | env var holding the bearer: any credential. **Named, it is the only source** — an unset variable is exit `4`, never a fallback to your login |
| `--api-key-env <VAR>` | `OXY_API_KEY` | env var holding the API token for `/external/api` |
| `--service-account <id>` | `OXY_SERVICE_ACCOUNT` | in GitHub Actions, or with `OXY_OIDC_TOKEN_FILE`: the **ID** of the service account the trusted-access exchange acts as |
| `--org <slug>` | — | value for the `{org}` placeholder |
| `--workspace <id>` | — | value for the `{workspace}` placeholder |
| `--project <id>` | — | value for the `{project}` placeholder |
| `--customer <name>` | — | act as though run inside this customer's repo |
| `--quiet` | — | suppress progress messages on stderr |
| `-y, --yes` | `OXYC_YES` | confirm whatever the command would ask about. A command with nothing to confirm accepts it too |

### Confirmations never wait on an agent

A command that creates a billable resource or destroys something prints its
plan and asks `[y/N]` — only when a person can answer. Off a terminal, on CI
(`CI`), under a recognised agent (`OXY_AGENT`, `CLAUDECODE`) even inside a
pseudo-terminal, or with `OXYC_NO_PROMPT=1`, it never prompts: it exits `8`
at once, sends nothing, and says how to confirm. To run unattended, pass
`--yes` (or `-y`) per command, or set `OXYC_YES=1` once for the session and
every confirmation passes. `oxyc mcp` ignores `OXYC_YES`: its destructive
tools take `confirm=true` per call.

### Environments

`--env` takes a name or any URL. Anything not in this table is used as a URL.

| `--env` | URL |
| --- | --- |
| `local` | `http://localhost:5173` |
| `dev`, `development` | `https://aip.dev.oxy.tech` |
| `staging` | `https://aip.staging.oxy.tech` |
| `production`, `prod` (default) | `https://app.oxygen-hq.com` |

Credentials are stored **per deployment**, and the default is production. A
401 against dev usually means you are logged into prod — pass `--env` to
`login` and to the call.

## `oxyc api`

```
oxyc api <path> [flags]
```

`<path>` is relative to `/api`; a leading `/` or `api/` is accepted. One
exception: `customer-apps/…` is sent as written, because `/customer-apps/<org>/<app>/…`
is where an app's bundle is served. The app registry API is `api/customer-apps/…`
— spell the `api/` out for it (a 404 on the bare form says so).

| Flag | Meaning |
| --- | --- |
| `-X, --method <verb>` | HTTP method. Default GET, or POST when a body is present. |
| `-f, --raw-field <k=v>` | string parameter |
| `-F, --field <k=v>` | typed parameter — `true`, `3`, `["a"]`, `@file`, `@-` |
| `-H, --header <name:value>` | extra header (repeatable) |
| `--input <file\|->` | raw request body from a file, or `-` for stdin |
| `-q, --jq <expr>` | filter the response through jq (the `jq` binary, else an embedded jq) |
| `--md` | render the result as a markdown table |
| `--paginate` | follow every page and return one document |
| `--paginate-key <field>` | the field holding the rows, when the guess is wrong |
| `--max-pages <n>` | stop after `n` pages (default 100) |
| `--slurp` | with `--paginate`, emit an array of pages instead of merging |
| `--cache <duration>` | reuse a recent successful GET (`30s`, `5m`, `2h`) |
| `-i, --include` | print the status line and response headers |
| `--silent` | make the request, print nothing |
| `--verbose` | log the request before making it |
| `--timeout <duration>` | request timeout (default `2m`) |

**Bodies.** `-F 'ids[]=a' -F 'ids[]=b'` accumulates into an array. On GET, HEAD
and DELETE, fields become query parameters instead of a body.

**Placeholders.** `{org}`, `{workspace}`, `{project}`, `{customer}` and `{me}`
are resolved from the customer repo you are standing in, from an org URL passed
to `--env`, or from `--org` / `--workspace` / `--project`. An unresolvable
placeholder is an error naming the flag that fills it — never a literal sent to
the server.

**Surfaces.** The path selects how the credential is sent. `/api/**` sends it
as a bearer — whichever one [resolves](#authentication). `/external/api/**`
sends `X-API-Key` from `$OXY_API_KEY`, which holds an API token (`oxy_pat_…`,
`oxy_sat_…`, `oxy_ci_…`). With none set, an
`OXY_TOKEN` holding either of those stands in for it, so one `OXY_TOKEN` covers
both surfaces. A session token never does.

**`--paginate` is a heuristic.** Oxy sends `Link: rel="next"` on some endpoints
and nothing on others; where there is no header, `oxyc` reads `next_offset`
(and asks again with `?offset=`), then `pagination.has_next`, then `has_more`,
then `page < total_pages` (asking again with `?page=`). Nothing recognised
means one page, and it warns when the server said nothing at all.

```bash
oxyc api {org}/workspaces --md
oxyc api {workspace}/threads -q '.threads[].title'
oxyc api {workspace}/sql/query -X POST -f 'sql=select 1' --md
oxyc api /admin/users --paginate --md
```

## Discovery

```bash
oxyc routes [filter] [--json] [--all] [--refresh]   # endpoints this deployment mounts
oxyc schema <path> [-X <verb>]                      # request/response shape for one
oxyc openapi                                        # the whole OpenAPI document
```

`routes` is served by `GET /api/_catalog`, so it describes the deployment you
are talking to rather than a baked table. It is cached per host; `--refresh`
re-asks. `--all` includes ide-only and worker-only mounts. `--json` adds each
route's surface and fleet role.

## Asking an agent

```bash
oxyc ask <workspace-id> <agent> "How many orders last week?" [--thread <id>] [--wait <s>] [--json]
```

One request: the server waits up to `--wait` seconds (1 to 45, default 45) for the
answer, and the answer goes to stdout so it pipes. It is the route a custom app's
`useAskAgent` calls, as the person logged in.

- **The agent asked a clarifying question:** the question and its suggestions go to
  stdout, exit `0`; answer with `oxyc ask … --thread <id> "<answer>"`.
- **Still running when the wait runs out:** exit `0`. The ask keeps running on the
  fleet, and stderr names the run and the thread to read it in. `--json` carries
  `status: "running"` for a caller that branches.
- **The ask failed, timed out or was cancelled:** exit `1`, with the error.

## Authentication

```bash
oxyc login [--env <e>] [--login-env <e...>] [--assume <org> -r <why>] [--browser | --no-browser [--approver <email>] [--no-wait]]
oxyc whoami [--json]        # who the credential is, and what it can reach
oxyc token                  # print the bearer, for a raw curl
oxyc login-link [--next <path>] [--json] [--open]   # a one-time URL that signs a browser in
oxyc logout                 # revoke the cached token, then forget it
oxyc tokens list [--json]   # your personal access tokens
oxyc tokens revoke <id>
oxyc tokens revoke --current   # end the token in OXY_TOKEN
oxyc tokens create          # opens Settings → Organization → API tokens
oxyc tokens create --sandbox-agent --app <org>/<app> [--app …] [--hours 8] [--name …] [--browser | --no-browser [--approver <email>]]
oxyc tokens create --agent [--standing] [--hours 8] [--name …] [--browser | --no-browser [--approver <email>]]
oxyc tokens create --org-service-account <org>/<account> [--role member|admin] [--token-name …] [--expires-in-days 90] [--set-app-secret <org>/<app> --key <KEY> [--app-env production|staging]] [--browser | --no-browser [--approver <email>]]
```

**An agent runs on its own token, never on the person's `oxyc login`.** Which
one depends on the task:

| The agent is… | It mints | Which reaches |
| --- | --- | --- |
| building a custom app in a sandbox | `tokens create --sandbox-agent --app …` (`oxy_sbx_…`) | the sandboxes of the apps it names, and nothing else |
| doing anything else: reading data with `oxyc api`, reproducing a bug against live data | `tokens create --agent` (`oxy_pat_…`) | everything its approver can, for hours |

Both are approved once in the browser by the person the agent works for, both
are printed once as `export OXY_TOKEN=…` and never stored, and both end with
`tokens revoke --current`. After a mint, pass `--token-env OXY_TOKEN` to every
command: a named variable is the only source, so a command that lost the
variable exits `4` instead of quietly running on the person's cached login.

**Every command resolves its credential the same way, first match wins:**

1. **`OXY_TOKEN`** (or the variable `--token-env` names). It holds any
   credential, and all are sent as a bearer: an API token — a personal access
   token (`oxy_pat_…`), a service account token (`oxy_sat_…`), a CI token
   (`oxy_ci_…`) or a sandbox agent token (`oxy_sbx_…`) — a publish token, or a
   session token. A blank value counts as
   unset. An agent token is a personal access token by its prefix: only its
   own description tells it from a login (`oxyc whoami`). The value
   `from-proxy` means the token is not on this machine at all: see
   [A token the proxy adds](#a-token-the-proxy-adds).
2. **The login cache** — what `oxyc login` stored for this deployment.
3. **GitHub OIDC**, in a GitHub Actions job granted `id-token: write`: the job's
   OIDC token is exchanged, once per process, for a fifteen-minute token acting
   as a service account, and that token is revoked when the command ends. See
   [CI without a stored secret](#ci-without-a-stored-secret).

**Naming the variable stops the list at 1.** With `--token-env <VAR>`, and
always in `oxyc mcp`, an unset or empty variable is an auth error (exit `4`):
the login cache and the OIDC exchange are not tried. The flag says which
credential runs the command — an agent's scoped token, typically — so a typo in
the name must not quietly run it as whoever last ran `oxyc login` on the
machine. A person who wants `oxyc mcp` on their own login starts it with
`--login`. `OXY_API_KEY` is unaffected: a command that can use one on its own
(`checks run`, the sandbox verbs) still does.

`OXY_API_KEY` holds an API token, and is honoured where it always was — the
`/external/api` surface, and `checks run`. The name is historical: it held a
legacy API key until those were removed.

**Legacy API keys were removed.** The older `oxy_…` key reached everything its
owner could and couldn't be limited to workspaces. A request carrying one is now
answered `401` naming its replacement, so if an integration of yours stopped
working, mint a token and set it where the key was — the header is the same.
`oxyc whoami` still calls one a `Legacy API key`, and adds that it was removed.

**`login`** runs a browser loopback flow. Against a current deployment it
receives a one-time code and exchanges it (PKCE) for a **personal access
token** named `oxyc on <hostname>`: revocable, a year, and replacing that
machine's previous one. No credential travels in a URL. Against a deployment
that predates the exchange it stores the session token the page hands back,
exactly as before, and says so — nothing needs upgrading first, in either
direction. `--login-env` is repeatable and comma-separated
(`--login-env dev,staging`); the browser opens once per environment, in
sequence.

**`logout`** revokes the cached token on the server, best-effort, then removes
it from this machine whatever the server said. It never touches `OXY_TOKEN`.

**`whoami`** makes a live call, so an expired or revoked credential fails here
rather than reading as fine from the cache. For a token it also prints what the
token is and what it can reach — `all access`, or one line per grant with the
role it is capped at, and any organization whose policy blocks it. For a legacy
API key it prints `Legacy API key`, and that legacy keys were removed. For an
agent token it says `agent token`, who approved it, whether it
carries their staff or partner access, and when it expires. When a token in
`OXY_TOKEN` is refused (exit `4`), the advice is never to log in — a login
cannot replace what is in the variable. An agent stops and reports.

**`token`** prints the bearer on stdout and nothing else. Inside a GitHub
Actions job with nothing stored it prints the token the job's OIDC identity
exchanges for — like `gh auth token` — and that one is **not** revoked on exit,
since the output is the token. It still expires in fifteen minutes.

**`tokens`** manages personal access tokens, and the server allows that from a
**browser session only**: a token that could list, mint or revoke tokens could
outlive its own revocation. Since `login` now stores a token, `tokens list` and
`tokens revoke` usually answer with a pointer to the web app (Settings →
Organization → API tokens → Personal access tokens,
`<deployment>/?settings=account.tokens`, an old link the web app still sends
there); they work
from a login that stored a session token. `tokens create` always opens that
page — a new token's secret is shown once, and a terminal is the wrong place.

**`tokens create --sandbox-agent`** is the exception, and the one command an
agent runs to get its own credential. It mints a **sandbox agent token**
(`oxy_sbx_…`): the [sandbox loop](#sandboxes) on one to five named apps, in
sandboxes the token created, for 8 hours by default (`--hours`, 1 to 168) —
and nothing else on the deployment.

```bash
eval "$(oxyc tokens create --sandbox-agent --app acme/store --env dev)"
```

It opens the same browser loopback as `login`, with the apps and the lifetime
on the page; the agent's operator approves once, under their own session.
Stdout is the single line `export OXY_TOKEN=oxy_sbx_…`, printed once, and
everything else is on stderr. It holds no credential while it runs, never
writes the credentials file, and revokes no other token. `--app` is
`<org>/<app>` and repeats; arguments are checked before the browser opens
(exit `2`). Only staff who can open the app's sandboxes can approve.

**`--no-browser`** is the same approval for a machine no browser can reach
(a cloud container, a CI runner, a remote dev box), where the loopback's
`127.0.0.1` port is not the approver's. Instead of opening a page, `oxyc`
asks for a device code (`POST /api/auth/cli/device`) and prints, on stderr,
a URL (`<deployment>/cli-auth/device?code=…`) and an eight-letter code. The
operator opens the URL on any device where they are signed in, types the
code from the terminal (the page never shows it), and approves; `oxyc` polls
(`POST /api/auth/cli/device/poll`, with the PKCE verifier) and prints the
token exactly as above. A request lives ten minutes. A decline, or a refusal
on the page, stops the command with exit `4` (`access_denied`) and the
reason; nobody deciding in time is exit `7`. It works the same for
`tokens create --agent` and for `oxyc login`, with one difference: a token
approved by device code **never carries staff or partner access**, since
whoever started the request collects it and the approver cannot see who that
is. `--standing --no-browser` is a usage error (exit `2`), and a login made
this way reaches only what its approver's organization memberships do.

**`oxyc login` picks the device code itself where no browser can reach this
machine**, the way `gh auth login` prints a URL and a code: in a Claude Code
remote session (`CLAUDE_CODE_REMOTE`), a GitHub Codespace, over SSH (unless
`BROWSER` names an opener, as VS Code Remote-SSH does), and on Linux with no
`DISPLAY`/`WAYLAND_DISPLAY` (WSL excepted). It says which, on stderr.
`--browser` forces the loopback, `--no-browser` the device code, and
`OXYC_HEADLESS=1`/`0` does either without a flag. `tokens create --agent` and
`--sandbox-agent` decide the same way.

**On a CI runner** (`CI`, `GITHUB_ACTIONS`, `GITLAB_CI`, `BUILDKITE`) nobody can
approve anything, so `oxyc login` and `tokens create --agent|--sandbox-agent`
refuse at once with exit `4` instead of waiting ten minutes, and name what needs
no person: `OXY_TOKEN` from a CI secret, or a GitHub OIDC service account
(`--service-account`). Pass `--no-browser --approver <email>` to have a person
approve from their device anyway (an exported `OXY_APPROVER` counts with
`--no-browser`, `--no-wait` or in a Claude Code cloud session, never where oxyc
only detected SSH or a Codespace; on a runner only the flag lifts the refusal); `OXYC_HEADLESS` or `CLAUDE_CODE_REMOTE` also
lifts the refusal. The approval URL and code are printed even with `--quiet`.

**`oxyc login --no-wait`** is the device code for a caller that cannot watch a
command still running — an agent sees a command's output only when it ends.
It starts the request, prints the approval URL **alone on stdout** (the code
and the next step on stderr) and exits `0`. Once the person has approved,
**`oxyc login` again, with the same `--env`/`--target`**, collects that same
request in one poll and caches the token as any login does; before approval it
prints the URL again and waits. The request (device code and PKCE verifier) is
kept in `login-pending.json` beside the credentials file, owner-only, until it
is collected, refused or lapses (ten minutes). `--browser` skips it.
`--no-wait` is a usage error (exit `2`) with `--browser`, `--login-env` or
`--assume`; pass `--assume` to the `oxyc login` that finishes.

**`--approver <email>`** (env `OXY_APPROVER`, valid only with `--no-browser`;
anything else is a usage error, exit `2`) names who must approve, so nobody
has to hand them a URL: the platform tells that person itself, by push,
email and Slack DM where their organization connected it, and in their
Oxygen inbox. The notice never holds the code, so hand them the link from
your output, which carries it (one click), or they type the code on the
approval page. The notice links to `/cli-auth/device` without it, and
the request is then theirs alone: anyone else who finds the page is told
there is no such request. `oxyc` prints `Approval request sent to <email>`
beside the code and the URL; it prints that whether or not the deployment
knew the address, since the deployment never says. An address nobody holds
leaves a request nobody can approve: it lapses after ten minutes, so a typo
means running the command again with the right one. An agent still never
opens or approves the page.

What comes back is checked before anything is printed: it must be an
`oxy_sbx_`, described as `sandbox_agent` and not all-access, for exactly the
apps named, expiring no later than the hours asked for. Anything the check
cannot read — an app entry with no slugs, an expiry that is missing or not a
time — is refused rather than skipped. A deployment that predates sandbox
agent tokens would otherwise hand back an ordinary login token with the
approver's whole reach. On any mismatch the command prints nothing, revokes
what was minted, and exits `8`.

With that token in `OXY_TOKEN`, `oxyc` behaves differently in five ways:

- **An app resolves against the token's own list** (`GET /api/auth/token`),
  never the app listing (`GET /api/customer-apps`), which it may not call. An
  app it was not minted for is exit `5`.
- **Read-back uses `/api/customer-apps/{id}/…`** — `invocations list`,
  `invocations held` and `checks run` — the same routes every other credential
  uses; the token never reaches `/admin`.
- **Refused before any request, exit `2`:** an `--app-env` that is not
  `dev-<handle>`; `publish` without `--app-env`, or with `--promote`;
  `fn call`, `fn run`, `logs`, `invocations list` and `checks run` without
  `--app-env`; `env show` of production or staging; `env schedules`;
  `oxyc apps`, `tokens list` and `tokens revoke <id>`; and `oxyc api` against
  any path.
- **`whoami`** prints the token's description — `kind`, `expires_at`, the
  `apps` it reaches and its `minter` — and `--json` is that document as the
  server sent it.
- **`tokens revoke --current`** ends it (`DELETE /api/auth/token`). Exit `0`
  when it is revoked or was already dead. It works for any API token in the
  variable; a cached login is ended with `logout` instead.

A refusal from the server carries a hint an agent can act on — never "try
`oxyc login` again". Exit `4` under this token means it expired, was revoked,
or its minter lost access: stop and report.

**`tokens create --agent`** mints an **agent token** for everything that is not
a sandbox: a personal access token (`oxy_pat_…`) that reaches what its approver
reaches through their organization memberships, for 8 hours by default
(`--hours`, 1 to 168). It cannot be extended, edited or regenerated, and it
cannot create, extend or revoke tokens; it can open a browser session as itself
(`login-link`).

```bash
eval "$(oxyc tokens create --agent --env dev)"
```

The same browser loopback again, with the same guarantees: stdout is the single
line `export OXY_TOKEN=oxy_pat_…`, printed once, everything else is on stderr,
it holds no credential while it runs, never writes the credentials file and
revokes no other token. Arguments are checked before the browser opens (exit
`2`); `--agent` and `--sandbox-agent` together are a usage error.

`--standing` asks for the approver's staff or partner access as well. The
approver decides on the page, where it starts **off**: a token that comes back
without it is accepted, and stderr says so in one line. Without `--standing`, a
token that carries either is refused.

What comes back is checked before anything is printed: it must be a whole
`oxy_pat_`; it must describe itself (`GET /api/auth/token`) as `personal` with
`source` `oxyc_agent`; it must expire no later than the hours asked for; and it
must carry no standing that was not asked for. A deployment that predates agent
tokens would otherwise hand back an ordinary ninety-day login. On any mismatch
the command prints nothing, revokes what was minted, and exits `8`.

**`tokens create --org-service-account <org>/<account>`** mints a token
(`oxy_sat_…`) of an **organization's service account**: a credential that
belongs to the organization rather than a person, such as the one a custom
app's function holds to call that organization's admin routes. The account is
reused when the organization has one of that name, and created otherwise —
as a `member` unless `--role admin`. An existing account at another role is
refused, never changed. The token carries one grant over the whole organization
at the account's role, and lives `--expires-in-days` (default 90; the
organization's token policy may cap it).

```bash
oxyc tokens create --org-service-account acme/store-ops-tablets --role admin \
  --set-app-secret acme/store-ops --key TABLETS_API_KEY --env dev
```

Creating an account or minting its token is browser-session-only on the server:
a token asking gets `403 session_required`, so a leaked one can never mint its
successor. So this is the same browser approval as `--agent`, and it is
approved by an **owner or admin of that organization** (or staff in an assume
session for it), on a page that first asks the server what approving would
create — the organization, the account (new or existing) and its role, the
token's name, lifetime and reach — and shows that.

Where the token goes:

- without `--set-app-secret`, stdout is the token and nothing else, printed once;
- with `--set-app-secret <org>/<app> --key <KEY>`, it is written straight into
  that app's secret (`--app-env production`, the default, or `staging`) with
  `POST /api/customer-apps/{id}/secrets`, on this machine's own `oxyc login`
  (an owner or app admin), and **never printed**. The app is resolved before
  the browser opens, and must be in the account's organization.

Never written to the credentials file. What comes back is checked first — a
whole `oxy_sat_`, described by the server as that account's token with one
org-wide grant at the asked role, expiring no later than asked — and on a
mismatch, or a secret that could not be stored, the token is revoked with
itself and nothing is printed. Not `--service-account`: that global flag names
the account a GitHub Actions run acts as.

Credentials live in the OS config directory under **`oxy`** — the same file the
Rust `oxy login` wrote before it was removed, so an existing login still works:

- macOS: `~/Library/Application Support/oxy/credentials.json`
- Linux: `$XDG_CONFIG_HOME/oxy/credentials.json`

An entry may now also carry `token_id` and `expires_at`; both are optional, and
a file written before they existed loads unchanged. `OXY_CREDENTIALS_PATH`
overrides the path. Caches are separate, under `oxyc` (`~/.cache/oxyc`).

### A signed-in browser for an agent

Sign-in is passwordless — Google or GitHub OAuth, or a magic link — and an
automation agent can finish neither. **`login-link`** prints a one-time URL
that signs a browser in with the credential `oxyc` is running on, so the whole
sign-in is one navigation:

```bash
browser_navigate("$(oxyc login-link --env dev --next /ide)")     # Playwright MCP
```

```ts
// a Playwright script
const link = execFileSync("oxyc", ["login-link", "--env", "dev", "--next", "/ide"], { encoding: "utf8" });
await page.goto(link.trim());
```

Stdout is the URL and nothing else; what the link is goes to stderr.

- **The link works once and expires in minutes** (five, at the time of
  writing — the server's `expires_at`). The bearer is never in it: `oxyc`
  trades the token for a single-use ticket (`POST /api/auth/browser-ticket`),
  and the ticket and `--next` ride the URL's fragment, which is not sent to a
  server and so reaches no access log.
- **The session is bounded by the token.** It reaches what the token reaches
  and nothing more, lasts at most the `session_seconds` the server answers
  (stderr states it in hours), ends sooner if the token is revoked or expires,
  and cannot manage tokens.
- **It needs a personal access token** (`oxy_pat_…`) — what `oxyc login`
  stores. Any other credential is exit `4` with the next step: a session token
  from an older login, a service account, CI or publish token, or a removed
  legacy API key. A sandbox agent token is exit `2`, before any request. A deployment that
  predates sign-in links is exit `5`.
- **`--next <path>`** is where the browser lands: a path on the deployment
  starting with a single `/`. A URL, `//host` or a backslash is exit `2`, and
  no ticket is spent on it.
- **`--json`** prints `{ "url", "expires_at", "session_seconds" }` instead.
  **`--open`** also opens the link in your default browser — which uses it, so
  the printed URL will not work a second time.

### A token the proxy adds

`OXY_TOKEN=from-proxy` says an egress proxy adds the credential to each
request on its way out, and `oxyc` sends none. Use it in a Claude Code cloud
environment whose Oxy token is a **network secret**: the token stays in
Anthropic's proxy, never in the VM, so neither the agent nor a log can read it.

1. In the cloud environment's settings, add a network secret: **Allowed
   websites** `app.oxygen-hq.com` (and `*.oxy.tech` for dev and staging),
   header `Authorization`, prefix `Bearer`, value a personal access token or a
   service account token.
2. In its environment variables, set `OXY_TOKEN=from-proxy`. It is not a
   secret.
3. `oxyc whoami --env <env>` prints who the secret is, and a `via` line naming
   the network secret.

What changes under the sentinel:

- **No `Authorization` and no `X-API-Key` is sent** by any command, and the
  login cache and GitHub OIDC are not tried. A host the secret does not list
  gets a request with no credential.
- **The token's kind is unknown here.** `oxyc` reads a kind off a token's
  prefix to choose a path before it asks (a sandbox agent token's limits, a
  service account's machine surface). Under `from-proxy` none of those apply,
  and the deployment decides. `whoami` asks the server, so it still reports
  the token; the sandbox loop needs its `oxy_sbx_` token in the variable.
- **A refusal names the secret, not `oxyc login`.** A 401 says to check the
  secret's hosts, header and prefix, and that the token may have expired.
- **`tokens revoke --current` refuses.** It would end the secret's token for
  every session in the environment; revoke it in the web app, then delete the
  secret.
- A token minted into `~/.config/oxy/agent-token.env` (the cloud hook's file)
  sets `OXY_TOKEN` before every command, so it replaces the sentinel.

### CI without a stored secret

In a GitHub Actions job granted `id-token: write`, with no `OXY_TOKEN` set,
**any** `oxyc` command signs itself in — **as the service account the workflow
names, by its ID,** in `OXY_SERVICE_ACCOUNT` (or `--service-account`). It asks
GitHub for an OIDC token whose audience is `oxy:<the deployment's host>`, posts
it with the account's ID to `/api/auth/oidc/exchange`, and uses the
fifteen-minute `oxy_ci_…` token that comes back, revoking it on exit.

The audience is **worked out from the URL `oxyc` is pointed at** — the host of
the resolved `--env` / `--target`, lowercased, with a port only when it is not
the scheme's default: `oxy:app.oxygen-hq.com`, `oxy:aip.staging.oxy.tech`. It is
never asked of the deployment, and nothing a server says can change it. So the
token a job gives to a host is good at the deployment that calls itself by that
host and at no other: one handed to staging cannot be replayed at production,
and a server cannot talk the job into minting a token for somewhere else.
There is no shared fallback, and plain `oxy` is never requested.

A deployment that answers to a different address than the one `oxyc` was
pointed at — reached through an alias or a port-forward — refuses with
`wrong_audience` and names the address it does answer to: point `--target` at
that. One with no public URL configured (`OXY_API_URL`) takes no GitHub
sign-in at all; use `OXY_TOKEN` there.

What makes the deployment honour the job is a
**trust policy** on that service account, naming the repository, the workflow
file and the job's `environment:` — registered by `oxyc init-ci`, or in the web
app under Settings → Organization → API tokens → Service accounts → *the
account* → Trusted access.

**The account is always named, never guessed.** Anyone can register a trust
policy that names a repository they do not own, so the deployment matches a
run against the policies of the one account its workflow asked for and no
other. With no account named, `oxyc` attempts no exchange at all: `publish` and
`checks run` go straight to the app's registered publisher (below), and every
other command fails with "not authenticated", saying `OXY_SERVICE_ACCOUNT` is
what is missing.

**By ID, never by `<org>/<name>`.** An org's slug can be changed, and once the
org renames or is deleted the slug is free for anyone — who could create the
same account name under it and register a policy on your repository's public
ids. A workflow that said `acme/deployer` would then be naming *their*
account. An ID never changes hands, so it is the only thing the deployment
takes: anything else answers `400 service_account_required`, and `oxyc` does
not fall back from that. The ID is shown in the web app (Settings → Organization
→ API tokens → Service accounts → *the account*), and `oxyc init-ci` writes it
for you. `oxyc` passes the value through untouched; the answer still says
`<org>/<name>`, so the log reads as it did.

```yaml
permissions: { id-token: write, contents: read }
jobs:
  deploy:
    environment: production          # the trust policy requires it
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: actions/setup-node@v4
        with: { node-version: 20 }
      # or any oxyc command the grants allow
      - run: npx --yes @oxy-hq/cli publish --promote
        env:
          OXY_SERVICE_ACCOUNT: 3f2504e0-4f89-41d3-9a0c-0305e82c3301   # acme/deployer
```

Each command exchanges for itself, which is all a job running one command
needs. Several policies of the named account matching one run is not an error:
the oldest is used. The exchange is rate-limited per client address (60 a
minute); a `429` is waited out once, for its `Retry-After` (at most 60 s), and
retried before it fails.

The `setup-oxyc` action (`sdk/setup-oxyc`) does the exchange once for a whole
job: it installs `oxyc`, exports `OXY_TOKEN` for the later steps and revokes
the token in a post step. **It is not published yet** — `uses:
oxy-hq/setup-oxyc@v1` does not resolve, and a job naming it fails at "Set up
job" — so nothing here depends on it.

A refused exchange says what to fix: `no_matching_policy` prints the
repository, workflow, ref and event the run presented and where to register a
policy on the named account; `missing_environment`, `self_hosted_runner` and
`pull_request_target` name the rule that was not met. A deployment with no
exchange route (404) reads as "not authenticated", with that reason — except
in `publish` and `checks run`, which fall back to the app's registered
publisher, as they also do on `no_matching_policy` and when no account is
named.

### A service on another platform without a stored secret

A service whose platform signs identity tokens for it — ferret on ECS, through
AWS IAM outbound identity federation — signs in the same way, with its own
token instead of GitHub's. Write a token requested for the audience
`oxy:<the deployment's host>` to a file, set `OXY_OIDC_TOKEN_FILE` to that file
and `OXY_SERVICE_ACCOUNT` to the account's ID; `oxyc` reads the file, posts it to
`/api/auth/oidc/exchange`, and uses the fifteen-minute `oxy_ci_…` token that
comes back. When both are set, the file wins over GitHub's variables.

```sh
# On AWS: the workload's IAM role needs sts:GetWebIdentityToken. A regional
# STS endpoint, and RS256 (the signature Oxygen verifies).
aws sts get-web-identity-token \
  --region "$AWS_REGION" --endpoint-url "https://sts.$AWS_REGION.amazonaws.com" \
  --audience oxy:app.oxygen-hq.com --signing-algorithm RS256 --duration-seconds 300 \
  --query WebIdentityToken --output text > /tmp/oxy-token

OXY_SERVICE_ACCOUNT=3f2504e0-4f89-41d3-9a0c-0305e82c3301 \
OXY_OIDC_TOKEN_FILE=/tmp/oxy-token \
  oxyc api /api/orgs --target https://app.oxygen-hq.com
```

An org admin registers the issuer, then a trust policy on the account saying
which of its tokens may act as it (Settings → Organization → API tokens →
Service accounts → Trusted access). For AWS that is the account's issuer URL and
the IAM role's ARN; the policy's menu shows these commands filled in. Any other
OIDC issuer works through **Custom OIDC**: its keys, and the claims a token must
have. The file is read again on each exchange, so whatever writes it picks the
token; an issuer registered as single use (the AWS preset is) refuses the same
token twice. A token must be asked for with a life of at most an hour.
Refusals name what to fix: `unknown_issuer` (the issuer is not registered in
the account's org), `replayed`, `token_lifetime_too_long`, `wrong_audience` (it
says which audience to ask for), `no_matching_policy` (no policy's conditions,
for AWS the role, match the token), `ambiguous_policy` (more than one does).

## Acting as an organization

```bash
oxyc assume start --org <slug|uuid|url> -r "<reason>"
oxyc assume status [--json]
oxyc assume end [--org <slug>] [--all]
```

Sessions last **60 minutes and are not renewable** — re-running `start` returns
the existing session rather than extending it. `--org` is optional when `--env`
is itself an org URL. The reason is recorded in the audit log.

The session belongs to your account, not this terminal, so your browser shares
it and `end` ends it in both. A staff 403 on a tenant surface is usually no
active session rather than a role problem; `assume status` answers "none"
without failing.

## OLTP databases

Staff can see and request an org's transactional Postgres — the store behind
`ctx.oltp` — without a shell on the server.

```bash
oxyc oltp status [--org <slug|uuid|url>] [--json]
oxyc oltp provision --org <slug|uuid|url> --writer app:<slug> [--writer pipeline:<source> …] [--yes] [--json]
oxyc oltp provision --org <slug|uuid|url> --branch staging [--yes] [--json]
oxyc oltp reset --org <slug|uuid|url> --branch staging [--yes] [--json]
oxyc oltp dsn --org <slug|uuid|url> [--role analyst|app:<slug>|pipeline:<source>] [--json]
oxyc oltp connect --org <slug|uuid|url> [--role analyst|app:<slug>|pipeline:<source>]
oxyc oltp expose --org <slug|uuid|url> --writer app:<slug>|pipeline:<source> [--revoke] [--json]
oxyc oltp deprovision --org <slug|uuid|url> [--writer app:<slug>|pipeline:<source>] --yes [--json]
oxyc oltp audit --org <slug|uuid|url> [--json]
oxyc oltp rotate --org <slug|uuid|url> --role app:<slug>|pipeline:<source> --yes [--json]
oxyc oltp apply --org <slug|uuid|url> [--workspace <id>] --yes [--json]
oxyc oltp changes resync <org-slug>/<app-slug> [--table <name>] [--app-env production] --yes [--json]
oxyc oltp changes interval <org-slug>/<app-slug> --seconds <n> | --clear [--json]
oxyc oltp changes sync <org-slug>/<app-slug> [--json]
oxyc oltp changes status <org-slug>/<app-slug> [--backlog] [--json]
```

`status` lists every org, with a database or without; with `--org` it shows
that org's store and writers, and its Postgres major (`pg 17 (provisioning now
uses 18)` when a managed tenant differs from the default; `--json` carries
`pg_version`, `default_pg_version` and `pg_version_drift`). `status`, `provision` and `reset` never print a
credential.

`dsn` prints a connection string, bare on stdout so a script can capture it
(`--json` gives `{role, dsn, writable}`). `connect` runs the local `psql` with
it, passing the password in `PGPASSWORD` rather than on the command line, and
exits `1` if `psql` fails (`7` if `psql` is not installed). Both default to the
read-only `analyst`; a writer role is a live write credential to one schema.
Each disclosure is audited on the server. There is no `--role owner`: the
migration owner's credential is not handed out.

`expose` lets the read-only analyst read a writer's schema (`app_*` is hidden
by default, `raw_*` visible); `--revoke` withdraws it.

`deprovision --writer` drops one writer's schema, role and data and leaves the
rest of the database; without `--writer` it destroys the org's whole database
at the provider. Both are irreversible, so both print what they would destroy
and exit `8` unless `--yes` is given; there is no prompt. An org with no
database is a no-op that exits `0`.

`audit` reads every role in the org's database from `pg_roles` — whether it
is still confined (no `superuser`, `createdb`, `createrole`, `bypassrls`,
`replication`, and no membership) and what it can reach outside its own schema
— and exits `9` when it finds any violation, `--json` included (the report is
the server's, its verdict in `clean`). It opens a session as the owner, so it
wakes a suspended compute; a database that would not open one exits `7`.

`rotate` re-mints one writer's password, reseals it and re-asserts its
confinement. The old password stops working at once and the new one is never
shown (`--json` gives `{writer, role, schema}`), so it exits `8` without
`--yes`. Only writers rotate; the analyst and the owner are re-minted by
`provision`. Both are audited on the server, and both replaced the Rust `oxy
oltp audit | rotate`, whose blanket exit `1` is now `9` / `8` / the table's.

`apply` runs the workspace's compiled `schemas/*.sql` that the org's database
has not run, as its owner, then re-grants every writer over its schema (so it
also repairs `permission denied for table`). It reads the workspace's newest
successful compile on the server, never a checkout; `--workspace` names it when
the org has more than one (otherwise exit `6`). DDL is not undone, so it exits
`8` without `--yes` and sends nothing. A migration that fails exits `9`,
`--json` included (the server's body: `applied`, `already_applied`, `failed`,
`ok`; `applied` names the files this call committed before the failure, which
stay applied). Another apply holding the org's lock exits `7`, and so does an
apply the server cut off after 50 seconds (`timed_out: true`, with `applied`
naming what landed): a re-run resumes at the first file the database has not
run. It is audited on the server (a row before the DDL and
one after), and replaced the Rust `oxy oltp apply`.

`changes resync` re-baselines an app's captured tables in the OLTP change stream
(`--table` for one, else every captured table) and removes the holds that
resolves. The unshipped log rows of a held table are discarded, since its new
baseline replaces them, and each table with its row count is printed; a writer
held past the relay's ceiling is baselined whole, whichever table is named. It
exits `8` without `--yes` and sends nothing. Only production has a change
stream (`--app-env production`, the default); a `409` means the org's
`oltp_changes` flag is off or a generation bump is re-stamping.

`changes interval` paces the app's org's change-stream passes to at least
`--seconds` apart (0 to 86400), so a busy store ships fewer, larger commits;
`--clear` goes back to the relay's own cadence (a pass about every 10 seconds
while the store is written). The interval is the org's, for every app it has.
A write after the store sat idle past the interval still ships at the next
sweep. One of `--seconds` and `--clear` is required (exit `2`, nothing sent).
It can be set before the org's `oltp_changes` flag is on. `changes sync`
queues a pass now, whatever the interval; a `409` means the flag is off.
`changes status` prints the org's relay mark (its interval, last change, last
drain, how long work has waited, failures) and the app's holds; `--backlog`
also counts the rows waiting in the org's store by table, which opens the store
and so wakes a suspended compute. All three are staff only; `interval` and
`sync` are audited on the server.

`provision` prints what it will create and asks first, because it calls a paid
provider; without a terminal it refuses unless `--yes`. It is idempotent — an
existing database or writer is reconciled, not duplicated. `app:<slug>` is
derived the way the platform derives `ctx.oltp`'s schema (`app:store-ops` →
`app:store_ops`, schema `app_store_ops`); `pipeline:<source>` names
`raw_<source>`. A 404 can be an org outside your staff grant's scope, and an
active `assume` session closes `/admin`.

`--branch staging` also cuts the org's **staging branch**: one copy of the whole
database per org, which every app's staging environment writes to. It is made
only by this flag — never by a publish — and re-running it mints whatever a
writer added since the cut needs, without resetting anyone's data. `status`
shows its age and calls it stale past 30 days; nothing resets it on a timer.
`reset --branch staging` re-copies it from production, discarding every app's
staging data in the org, so it lists those apps and asks first (`--yes`
without a terminal).

## Workspace secrets

Staff can copy a workspace's secret to another workspace **by reference**: the server
opens the value and seals it for the destination in one transaction, so no client, and
no terminal, ever holds it.

```bash
oxyc secrets copy <NAME> --from <org-slug|workspace-uuid> --to <org-slug|workspace-uuid> -r "<why>" [--overwrite] [--json]
```

An org slug (or org URL) means that org's one workspace; a workspace UUID is used as
it is, which is also how to name one of several. It prints the secret's name and the
destination, and nothing else: there is no flag that reads, takes or prints a value.
`--json` is the server's answer, `{id, name, workspace_id, outcome}`, with `outcome`
`created` or `replaced`. The reason is required and recorded in the audit log of
**both** workspaces, beside the secret's name and which way it went.

It replaces two assume-role sessions (which cannot be live at once) around a
`GET .../secrets/{id}/value` and a `POST .../secrets`, with the plaintext in a
terminal between them. Do not start a session for it: the route is on the staff
console, which an active session closes, so a live one answers `4` (`oxyc assume end`
first).

- **Staff only.** The caller needs the standing `oxyc assume start` needs over **both**
  orgs (a Global Admin or the Global Owner, scope included), and must be able to reveal
  secrets in the source by hand. An org owner or admin with no platform standing is
  refused even when they administer both workspaces. A partner, an App Operator, a
  service account and a sandbox agent token are refused too. An org outside your grant
  answers `5`, like any scope boundary on the console.
- **Workspace secrets only.** A name with a `/` is an app's own secret (`apps/<id>/...`)
  and is refused (`6`).
- **An existing name is refused** (`8`, nothing is written) unless `--overwrite`, which
  replaces the value the way a rotation does (the row and its description stay).
- A missing source secret is `5`, naming the secret and listing no other.

## Airhouse tenants

Staff can see a workspace's Airhouse tenant — the warehouse behind
`ctx.airhouse` and `type: airhouse_managed` — repair it, and rotate its
service account, without the admin console or a database URL. The server provisions a workspace's tenant itself; `provision` is the
repair and backfill tool, for a workspace that predates that or whose tenant or
service account did not come up.

```bash
oxyc airhouse status [--workspace <id>] [--json]
oxyc airhouse provision --workspace <id> [--yes] [--json]
oxyc airhouse rotate-sa --workspace <id> --yes [--json]
```

`status` lists every workspace, with a tenant or without; with `--workspace` it
shows that workspace's tenant and whether its service account is bound. The
fleet read is capped, and the cap falls on workspaces without a tenant, so a
workspace missing from a capped page is reported as possibly cut rather than
nonexistent. No credential is ever printed.

`provision` prints what it will create and asks first, because the tenant name
(`oxy-ws-<workspace id>`) is global and cannot be reused; without a terminal it
refuses unless `--yes`. It is idempotent — an existing tenant is reconciled
(a missing service account is bound), not duplicated. `--workspace` takes the
workspace's UUID. A 404 can be a workspace outside your staff grant's scope, a
503 is a deployment with no Airhouse configured, and an active `assume` session
closes `/admin`.

`rotate-sa` is the response to a suspected bearer leak: it revokes the
workspace's service account at Airhouse and mints a fresh one under the same
name. The old account stops working at once (credentials already minted under
it last until they expire, 24h at most), so it always needs `--yes`, terminal
or not, and exits `8` without it after printing what it would revoke. `--json`
prints `{ workspace_id, old_sa_id, new_sa_id, rotated_at }`; the new bearer is
never shown. 404 is no workspace, no tenant, or one outside your grant; 409 is
a tenant with no service account (provision first); a 502 may have revoked the
old account without binding a new one, so run it again (the revoke is
idempotent). It replaced the Rust `oxy admin airhouse rotate-sa`.

## Evals

Run a workspace's `.test.yml` evals (LLM-judged, over its `.agentic.yml`
agents) on a deployment: the counterpart of `oxy test`, which runs them on a
local checkout.

```bash
oxyc evals run [<file>.test.yml] --workspace <id> [--case <c>] [--tag <t>] [--regrade <results.json>] [--min-accuracy N] [--threshold-mode average|all] [--wait [s]] [--detach] [--json] [--output-json [file]]
oxyc evals wait <run_id> --workspace <id> [--min-accuracy N] [--threshold-mode average|all] [--wait [s]] [--json] [--output-json [file]]
```

`run` queues the eval for the deployment's worker fleet
(`POST /api/{workspace_id}/evals/runs`) and polls it to the end. The deployment
runs the test files and agents the workspace has **compiled**, so push a new or
edited test file first (a file it has not compiled answers exit `5`). With no
file it runs every compiled test file. `--json` prints the results document and
`--output-json` writes it — byte for byte what `oxy test --output-json` wrote,
to the same default path (`<file>.results.json`, or `test-results.json`).
`--min-accuracy` exits `9` when the average (or, with `--threshold-mode all`,
any test file's) accuracy is below it; a failed, cancelled or timed-out run
exits `1`; `--wait <s>` gives up after `s` seconds with exit `7` while the run
goes on. `--detach` prints the run id; `wait <run_id>` reports it later.

## Airway pipelines

Run, backfill and inspect a workspace's airway ELT pipelines on a deployment,
and recover a pipeline whose single-flight lease is stuck. These replaced the
Rust `oxy airway` (deleted 2026-11-21), which ran pipelines from a local file
with the database URL.

```bash
oxyc airway run <pipeline_ref> --workspace <id> [--resources a,b] [--variables <json|@file|->] [--detach] [--json]
oxyc airway backfill <pipeline_ref> --workspace <id> --from <rfc3339> --to <rfc3339> [--granularity month|week|day] [--resources a,b] [--wait <s>] [--json]
oxyc airway backfill --resume <range_id> --workspace <id> [--wait <s>] [--json]
oxyc airway coverage <pipeline_ref> --workspace <id> [--json]
oxyc airway coverage --range <range_id> --workspace <id> [--json]
oxyc airway leases --workspace <id> [--json]
oxyc airway release-lease <pipeline_name> --workspace <id> [--yes | --force] [--json]
```

`run` starts the pipeline the deployment has **compiled** for the workspace's
served revision — queued for the worker fleet, never a `.airway.yml` on your
machine — then streams its events until a terminal one, and exits with the run
row's outcome: `0` done (a partial failure included), `1` failed, cancelled or
timed out. `--json` prints one `{seq, event_type, payload}` object per event
(the server adds `attempt` to each payload). Nothing from your shell's
environment is sent: a pipeline's `{{ VAR }}` templates render from
`--variables` only, which is stored with the run — credentials go through
`*_var` keys and the workspace's secrets. A backfill takes no variables.
Ctrl-C stops watching, not the run. To
try an unmerged edit, push a branch and use `oxyc preview run <branch>
airway_sample <ref>`. A pipeline already running answers `409` (exit `6`); a
ref the served revision does not have yet answers `503` (exit `7`).

`backfill` records a range of `[from, to)` split into chunks and queues its
drive, then returns; `--wait` polls the range until it settles and exits `1`
if chunks were left not done. Each call is a new range; `--resume <range_id>`
re-drives a range's not-done chunks (an unfinished range for the same window
is named before a new one is started). `coverage <ref>` lists the pipeline's
ranges; `--range` shows one range's missing periods.

`leases` lists what holds each pipeline, flagging lapsed rows (which block
nothing). `release-lease` takes the pipeline's NAME as `leases` prints it,
shows the holder and asks first; with no terminal it refuses (exit `8`) unless
`--yes` (release the holder it just listed, and only that run) or `--force`
(release whatever holds it). If the holder changed before the delete, nothing
is released and it exits `6` naming who holds it now. Both need a workspace
admin; staff act inside a tenant through `oxyc assume`.

## App pipelines

An app pipeline is an `oxy-app.json` `pipelines` entry: pages pulled by the
app's `pipelineSource` function and loaded into Airhouse. `oxyc pipeline` reads
its status, runs, resets or rewinds it, and reads back what it landed, in one
app environment.

```bash
oxyc pipeline status <org>/<app> [<pipeline>] [--app-env <name>] [--json]
oxyc pipeline run <org>/<app> <pipeline> [--app-env <name>] [--json]
oxyc pipeline reset <org>/<app> <pipeline> [--app-env <name>] [--yes] [--json]
oxyc pipeline rewind <org>/<app> <pipeline> (--cursor <json> | --clear) [--resources a,b] [--force] [--app-env <name>] [--json]
oxyc pipeline tables <org>/<app> <pipeline> [--resources a,b] [--keys [--offset <n>] [--limit <n>]] [--app-env <name>] [--json | --md]
```

All take `--app-env` (production when left out), `--env` and `--token-env`.
For now they need Oxy staff access (a platform App Operator grant): the routes
sit behind the staff app console's guards, and an app's own admins can't use
them yet. They get them in phase 4 of the pipelines design. A bare `403` (how
those guards refuse) from the app lookup or a pipeline route says so and exits
`4`; a `403` whose body says why keeps its own message. A sandbox agent token is
refused before any request: the server answers it `404` on every pipeline
route, its own sandbox's included.

**`status`** lists each pipeline the environment's build declares, or one:
the queued or running runs, the last run that ended (kind, trigger, status,
start and finish, pages, rows, error), the schedule and its next fire, and per
resource the disposition, whether a cursor is kept and its size, the epoch,
the tables it has landed and when its state was last saved. It never shows a
cursor's value. `--json` prints the server's answer: `{environment, pipelines}`,
or one pipeline, with camelCase keys.

**`run`** starts what the schedule starts: an incremental run and its first
page. It is single-flight. While an incremental run is queued or running,
nothing new starts and `run` prints `already running: run <id>` (exit 0).
While a reset or rewind is queued or running it is refused,
`409 control_in_progress` (exit 6).

**`reset`** drops every table the pipeline has landed and clears every
resource's cursor and state, so the next run pulls everything again. It prints
the tables it will drop and asks first. With no terminal, or under an agent, it
refuses (exit 8) unless `--yes`.

**`rewind`** sets the named resources' cursor (every resource when
`--resources` is left out) to `--cursor <json>`, written as the source writes
it, or clears it with `--clear`. The next run pulls from there. The server
refuses a rewind whose re-pull would land rows twice (`409
rewind_would_duplicate`, exit 6) unless `--force`.

Reset and rewind queue behind any page in flight, and print the request's run id.

**`tables`** reads back what the pipeline landed in the environment's Airhouse
schema (`app_<writer>` in production, `app_<writer>__<env>` elsewhere), for
each resource (or only `--resources`). For each table the resource's state
records, it shows the key the duplicate check groups by, the rows, the
distinct keys, how many keys sit on more than one row, and up to 100 of those
keys. With `--keys` it also shows one page of the root table's distinct key
values, in key order: at most 10,000 (`--limit`), from `--offset`. It says when
more follow and the offset to ask for next. A `replacing` table's buffer in
`<schema>_raw` shows its rows only: it keeps every version of a key until the
fold, so repeats there are not duplicates. A table the state names that
Airhouse does not have is marked missing. `--md` prints markdown tables, and
`--json` prints the server's answer.

It only reads. It takes no SQL: the server builds each statement from the
environment's schema and the resource's recorded tables and keys, checks that
each reads only that environment's schemas, and sends it on a read-only
Airhouse credential. Each read is audited like an app-data browser read:
who, the app and environment, the pipeline, the resources and how many values
came back, never the values. It needs more than the other verbs: not while the
org has locked Oxy staff out of its workspaces, and outside production, the
reach to open the app's non-production environments.

| Exit | When |
| --- | --- |
| `0` | a status, a new or joined run, a queued reset or rewind, a tables read |
| `2` | a bad flag, pipeline name or `--app-env`; a sandbox agent token; `--limit` outside 1–10,000, `--offset`/`--limit` without `--keys`, or `--json` with `--md` |
| `4` | not signed in, or not staff or an app admin |
| `5` | no such app or pipeline |
| `6` | the server refused: `control_in_progress`, `rewind_would_duplicate`, `cursor_too_large`, `unknown_resource` |
| `7` | retryable: the server could not read the pipeline or its state yet, or Airhouse (`airhouse_read_failed`) |
| `8` | `reset` not confirmed |

## Agentic agents

Ask a workspace's agentic agent a question on a deployment, follow and steer
its run, and read the workspace's runs. These replaced the Rust `oxy agentic`
(a one-release stub from 2026-11-24, deleted 2026-11-26), which ran a `.agentic.yml` from a local checkout with the database URL
and the LLM keys in your shell.

```bash
oxyc agentic run <agent> -q <question> --workspace <id> [--thinking-mode auto|extended_thinking] [--json]
oxyc agentic events <run_id> --workspace <id> [--after-seq <n>] [--json]
oxyc agentic answer <run_id> --answer <text> --workspace <id>
oxyc agentic cancel <run_id> --workspace <id>
oxyc agentic list --workspace <id> [--limit <n>] [--json]
oxyc agentic inspect <run_id> --workspace <id> [--json]
oxyc agentic status --workspace <id> [--active] [--watch <s>] [--json]
```

`run` starts the agent the deployment has **compiled** for the workspace's
served revision (`POST …/analytics/runs`, the chat's route), with the
workspace's own secrets and LLM keys — never a file on your machine, so push a
change before running it. `<agent>` is the agent's path inside the workspace
(`agents/sales.agentic.yml`, or `agents/sales`). Each run is a chat: it opens a
thread in your history, as the web app does. It streams the run's events
(`GET …/runs/{id}/events`) until `done` (exit `0`), `error` or `cancelled`
(exit `1`; the Rust command exited `0`), or a question: a run that stops to ask
something is suspended, and `run` exits `0` once the stream has been quiet for
a moment after it, naming `oxyc agentic answer`. `--json` prints the Rust
command's lines, one compact `{"seq","event_type","payload"}` object per event,
with three additions from the route: `attempt` in each payload, a
`recovery_resumed` event when the run was re-driven after a restart, and a
terminal event built from the run row when the run ended without one. A start
the agent cannot make answers `400` (exit `6`); a workspace not compiled yet
`503` (exit `7`).

`events` replays a run (from `--after-seq`), and follows it when it is still
going; it exits `0` whatever the run did. `answer` delivers the text and the run
resumes on the deployment (the Rust command only marked the row running); a run
not waiting for one is exit `6`. `cancel` asks the run's driver to stop.

`list`, `inspect` and `status` read the Orchestrator Dashboard
(`…/analytics/coordinator/{runs, active-runs, runs/{id}/tree}`), an Oxygen
Nexus surface: org owners and admins, Oxy staff, and members Oxy granted the
workspace; anyone else is `403 factory_access_required` (exit `4`). Their
`--json` keeps the Rust keys the routes carry: `list` is
`[{run_id, status, source_type, question, created_at}]`; `inspect` drops
`metadata`, `event_count` and `extension` and adds `agent_id`, `task_status`,
`attempt`, `trigger` and `llm_usage`; `status` drops `event_count` and adds
`task_status`. Timestamps are RFC 3339. `status` reads one run tree per listed
run, so it expands at most 20 runs, four at a time, and `--watch` refreshes no
faster than every 2 s.

## Running SQL and automations

Run a `.sql` file or an automation on a deployment. It replaced the Rust
`oxy run` (2026-11-24; its one-release stub was deleted 2026-11-26).

```bash
oxyc run <file.sql> [--database <name>] [-v KEY=VALUE ...] [--json] --workspace <id>
oxyc run <file.automation.yml> [-v KEY=VALUE ...] [--json] [--detach] [--timeout <s>] --workspace <id>
```

A SQL file's text is read here and sent to `POST /api/{workspace_id}/sql/query`;
it runs against the **deployed** database of that name, with the workspace's
secrets and your identity. `--database` is checked against
`GET …/databases` (unknown: exit `5`) and may be left out only when the
workspace has one database. `-v` renders the file's `{{ name }}` placeholders,
and only when given; any other Jinja, or a placeholder with no value, exits `2`
and sends nothing. The output is a table; `--json` prints the route's rows
(arrays of strings, header row first). The route stops at 10,000 rows, and
`oxyc` warns when a result reaches that.

An automation runs the definition the deployment has **compiled** for its
served revision, on the worker fleet, not the file here: push it first, or try
a branch with `oxyc preview run <branch> procedure <ref>`. The file's path from
the checkout root (the nearest directory above it holding `config.yml`) is its
ref. `oxyc` reads the deployed definition first (`404` exits `5`), starts the
run with `-v` as its `variables`, and polls it until it ends; `done` prints
`✓ <file>` and each task's result in task order, `--json` the final snapshot,
`--detach` just the run id. Exit `1` a run that failed, was cancelled or timed
out, or `--timeout` (default 3600s) ran out with the run still going (re-running
would start a second run; a failed status read is retried meanwhile), `4` not
signed in or not a member, `6` a failed query, `7` retryable, before anything
started. `--dry-run`, `--retry` and `--retry-from`
did not come across.

## Database schema sync

Write a workspace's `.databases/` schema files (each dataset's DDL and one
`<table>.schema.yml` per table) into your checkout. The server introspects the
warehouses the **deployed** `config.yml` names, with the workspace's secrets,
and renders the files; `oxyc` writes them. It replaced the Rust `oxy sync`
(2026-11-21; its one-release stub was deleted 2026-11-26).

```bash
oxyc sync [database] --workspace <id> [-d <dataset>]... [--tables <schema.table>]... [-o] [--dry-run] [--dir <checkout>] [--json]
```

Run it from the checkout's root (or pass `--dir`). Each request renders one
database (`POST /api/{workspace_id}/databases/sync` → `[{ path, content }]`);
with no database named, `oxyc` lists them and asks for each, so one failure
does not stop the rest, and a type sync cannot introspect (`airhouse_managed`,
`airhouse`, `mysql`) is skipped with a warning. An existing file is skipped
unless `-o`/`--overwrite`, which also prunes a stale file from each `models/`
directory it writes (never the database directory); with `--tables`,
`--overwrite` replaces only those tables' models, prunes nothing and keeps an
existing dataset `.sql`. `--dry-run` prints the
plan and writes nothing; `--json` prints `{dry_run, databases, files}`. Every
path is checked before anything is written: one outside `.databases/` in the
checkout, symlinks included, exits `8` and writes nothing. Exit `4` not signed
in or not a workspace admin, `5` no such database, `6` it cannot connect as
configured (or, named, cannot be synced), `7` the warehouse failed or the
sync outlasted the server's limit (narrow it with `-d`).

## Looker integrations

Check a Looker integration's credentials on a deployment. This replaced the
Rust `oxy looker test` (a one-release stub from 2026-11-21, deleted
2026-11-26), which read
`config.yml` from a checkout and the credentials from your shell.

```bash
oxyc looker test <name> --workspace <id> [--json]
```

The server checks what it serves: the integration from the workspace's
compiled `config.yml`, the client ID and secret from the workspace's secrets.
It signs in to Looker and lists the LookML models, and prints the first five.
One integration per call. A check that ran answers `200` with its verdict, and
a failed one exits `9`, naming the stage: `resolve` (a secret is missing),
`client`, `auth` (Looker refused the credentials), `connect` or `timeout`
(`base_url` did not answer). `--json` prints
`{ ok, stage, error, integration, base_url, models: [{ name, explores }], elapsed_ms }`,
on a failure too. `5` is no Looker integration by that name; `4` is a caller
who is not a workspace admin (staff act inside a tenant through `oxyc assume`).

## Feature flags

Staff-only control of the flags Oxy declares in its server code (the
registry `GET /api/admin/feature-flags` lists): the kill switch and the
targeting rules — per-org / per-user overrides plus a weighted fallthrough for
A/B splits. Flags are not created at runtime. **Every write hits the
deployment `--env` names (production by default) and takes effect for real
orgs**; it needs platform-operate standing (an `assume` session does not give
it).

```bash
oxyc flags list                                   # key, kill switch, rules summary, unit, scope
oxyc flags show <key>                             # rules in full, and any unreadable-rules error
oxyc flags set <key> --on|--off [--yes]           # the kill switch only
oxyc flags rules <key> --set-org <org>=<variant> [--set-org …] [--yes]   # slug or UUID; `org=` removes
oxyc flags rules <key> --set-user <uuid>=<variant>
oxyc flags rules <key> --remove-org <org> | --remove-user <uuid>
oxyc flags rules <key> --everyone <variant>       # everyone not overridden
oxyc flags rules <key> --split control=50,treatment=50   # percent; must total exactly 100
oxyc flags rules <key> --file rules.json | --clear       # replace wholesale | back to the plain switch
oxyc flags rules <key> … --dry-run                # print the rules that would be sent
oxyc flags eval --org <org> [--user <uuid>]       # what each flag serves them: variant, reason, bucket
oxyc flags org <org>                              # what a member of that org sees (client flags)
```

`rules` reads the flag first and edits the rules it has, so adding one override
leaves the other overrides, the fallthrough and the salt as they were. A flag
with no rules starts from what it serves today (kill switch on is the second
variant, off the first). Percentages become basis points; a total other than
100%, or a share finer than 0.01%, is a usage error (exit 2) rather than a
rounded split. The override flags are `--set-org` / `--set-user` because `--org`
is the global "which org" flag. `eval` is a preview and records nothing. Rules
saved behind an off kill switch do not apply until `set <key> --on`, and the
command says so.

Every write asks first and refuses without `--yes` when stdin is not a terminal
(exit 8). A rejected rule set (422: an unknown variant, a split that does not
total 100%, rules on a flag whose read sites do not pass the org) is printed in
the server's words and exits 6. A flag whose stored rules this build cannot
read (409) is edited only by `--file` or `--clear`. Guide:
`internal-docs/feature-flags.md`.

## Experiments

An experiment's whole lifecycle, as records on the deployment: a draft design
edited in place, priced, registered (which freezes it and makes it the run),
watched, aborted or reported. Every verb takes `--workspace <id>` and `--json`.

```bash
oxyc experiments list
oxyc experiments design <name> > promo.yml          # the config, as YAML
oxyc experiments create --file promo.yml           # a new draft
oxyc experiments edit <name> --file promo.yml      # overwrite the draft
oxyc experiments duplicate <name> <new-name>       # how a registered one is changed
oxyc experiments price <name> --candidate '<yaml|json|@file>' [--candidate …] [--wait]
oxyc experiments proposals <name>
oxyc experiments use <name> <proposal-id>          # pricing's keys onto the draft
oxyc experiments register <name> [--yes]           # freeze it; it becomes the run
oxyc experiments retrospective <name> [--yes]      # past dates only: analyse as its one run
oxyc experiments status <name>                     # flips, guardrails, compliance, estimate
oxyc experiments abort <name> --reason <text> [--levers off|keep] [--yes]
oxyc experiments interim <name> [--refresh [--wait]]  # the reading so far, badged not final
oxyc experiments result <name>                     # sealed until reported
```

A candidate is one design to price, tagged by `shape`:
`{shape: waves, wave_sizes: [20, 20], first_switch_on: 2026-11-02, spacing_days: 14}`
or `{shape: switchback, first_period_on: 2026-11-02, period_days: 7, pairs: 6}`
(`blocks`, `assign_by` and `alpha` are optional). One to six per request;
`--wait` polls until each is priced, refused or failed — a refusal is the
answer, not an error. Lengths count periods of the design's `grain` (day by
default; hour, week, month), and every date must start one: a Monday at week
grain, the 1st at month grain, a local whole hour at hour grain
(`first_period_on: 2026-10-26T14:00`).

`edit` sends the hash of the draft it read (or `--base-hash`), and `register` /
`retrospective` send the hash of the draft they just read, so an edit someone
made in between is a 409 rather than a silent overwrite or a design registered
unseen. `register`, `retrospective` and `abort` ask first, and refuse without
`--yes` when stdin is not a terminal. `result` on a run that is not reported
prints that it is sealed and exits 0: there is deliberately no effect number
before `reported`. `interim` is the registered analysis over the periods
finished so far on a live or closing run, labelled not final (its interval is
the fixed-horizon one, so reading it early overstates confidence); `--refresh`
asks for a fresh one and a run not in progress exits 0 with its state. A proposed coefficient
(`write_back` in the result) is applied by editing the workspace's repository and pushing. Staff reach a tenant workspace only inside an
`oxyc assume` session.

## Home layout

The org's home is laid out by one document: an ordered list of sections. A `widgets`
section is a group (it may repeat, each with an optional `title`) holding an ordered list
of the widgets custom apps declare, each at a named size. An item may carry `params` (the
widget's settings), a `title` and an `id`, so one widget can be placed as several copies,
one per store, named `app/widget#id`. A widget's view may ask to be re-read with
`refresh_after` (seconds). `oxyc home` lets an agent see what a person sees, then change it.

```bash
oxyc home show --org <slug> [--json]               # the home as text
oxyc home get --org <slug> > layout.json           # { revision, layout }, to edit
oxyc home apply --org <slug> -f layout.json [--dry-run] [--revision N] [--force] [--json]
oxyc home reset --org <slug>                       # back to the default
```

`--org` takes a slug, UUID or org URL, and is optional when `--env` is an org URL.

`show` combines `GET /orgs/{id}/home` and `GET /home/widgets?org=`: the sections in
order, each widgets group under its title (`Widgets` when untitled) and, for each
copy, `app/widget[#id] · Title · size`, a `params: store=mission` line when it has
settings, `refreshes every 5m` when its view sets `refresh_after`, its headline with the
level as a word (`[attention]`), detail, `progress 61/84` or the metric, up to three rows
and its button labels, then `not shown:` for every declared widget the layout leaves
out (`(Title, needs settings: store)` for one that needs settings a layout has not
given). `--json` prints both answers raw as `{ home, widgets }`. `get` prints
`{ "revision": N, "layout": … }`: the `effective_layout` (always a complete document)
and the revision it was read at, so `get`, edit the layout, `apply` round-trips.

`apply` reads that file (or a bare layout) from a path or `-` (JSON or YAML) and sends
the revision **your edit started from**: the file's, or `--revision N`. A layout someone
saved after your `get` is therefore **exit 8** ("the home layout changed since it was
read") rather than an overwrite. A bare layout with no revision is refused unless you
pass `--revision` or `--force`, which sends none and overwrites. A layout the server refuses is **exit 6**, with every problem listed at
once as `path: message (fix)`. `--dry-run` prints the home the layout would give, as
`show` does, and saves nothing (live views come from the saved layout, so a widget it
does not yet draw reads "no live view until it is saved"). Writing needs an org owner
or admin; staff need an `oxyc assume` session. Widget `sizes` and the view a widget
returns are in the `oxy-custom-apps` skill.

## Customer workspaces

A customer **is** a GitHub repo carrying the `oxy-customer` topic. Tagging the
repo is the whole of registration; there is no separate registry file. These
commands need `gh` authenticated.

```bash
oxyc list [--json] [--refresh]        # the customers
oxyc path <customer>                  # where their repo is on this machine
oxyc new <customer> [--display <name>]        # create, tag and scaffold a repo
oxyc import <org/repo> [--clone]              # tag an existing repo
oxyc remove|rm <customer> [--purge --yes]     # untag (never deletes the repo)
oxyc doctor [<customer>] [--all]              # report state, change nothing
oxyc update <customer> [--apply] [--diff-all] # drift from the workspace template
oxyc adopt <customer> [--apply]               # install managed files an import lacks
oxyc activity <customer> [--since <date>] [--repo <org/name>] [--write] [--json]
oxyc launch <customer> [claude-args...] [--here] [--dry-run]
oxyc repos [--refresh]                # where OUR repos are checked out
```

`update` and `adopt` **report by default and write only with `--apply`**.
Neither commits, branches or pushes. What they may rewrite is decided by
`template/.oxyc-managed`: an unclassified file belongs to the customer and is
never touched.

`launch` starts a Claude Code session scoped to one customer; `--here` runs in
the current directory while granting access to the customer's repo.

## Cloning a workspace's repository

```bash
oxyc workspace clone <workspace> [--env dev|staging|production] [--dir <path>]
                     [--open code|cursor|none] [--branch <name>]
```

Authoring happens in the workspace's repository, not in the product: clone it,
edit with VS Code, Cursor or an agent, and push. **A push to the default branch
compiles and deploys.** The in-app "work in your editor" panel prints exactly
this command.

`<workspace>` is the workspace's id (`oxyc api {org}/workspaces --jq '.[] |
[.id, .name]'`), or its name when `--org <slug>` says where to look. The command
reads `git_remote_url`, `default_branch` and `repo_subdir` from `GET
/api/{workspace}/meta`, prints the plan and runs plain `git clone --branch
<default branch> <url> <dir>` with **your** git and credentials: no token is
injected and the URL is not rewritten. `--dir` defaults to the repository's
name and must not exist or be empty; `--branch` checks out something other than
the default branch. A workspace that lives in a subdirectory of its repository
(`repo_subdir`) is opened at that subdirectory.

`--open code` runs `code <path>` (the default when `code` is on PATH),
`--open cursor` runs `cursor <path>`, `--open none` launches nothing. **An
editor is only launched from an interactive terminal**: in a pipe, a CI job or
an agent's shell the command is printed instead, whatever `--open` says.

It ends with three lines on stdout: the path to open, `push to <default branch>
to compile and deploy`, and how to preview a branch first (`oxyc preview
create <branch> --workspace <id> --wait`, staff only; see [Workspace
previews](#workspace-previews)).

Exit codes: `5` the workspace has no repository (connect one in its Settings) or
does not exist, `6` `git clone` failed (git's own message is printed above it),
`8` the target directory is not empty, `2` a bad flag.

## Standing a customer up

Ten steps across three credentials. `bootstrap` is the runbook plus the part of
it `oxyc` can do; the whole sequence, with what each step is and how it fails,
is [`internal-docs/customer-bootstrap.md`](../../internal-docs/customer-bootstrap.md).

```bash
oxyc bootstrap plan   <customer> [--crews]            # the sequence; reads nothing, writes nothing
oxyc bootstrap run    <customer> --owner <email>      # do what oxyc can, print the rest
oxyc bootstrap verify <customer> [--json]             # did every step land?
```

Shared flags: `--name <display>`, `--repo <owner/repo>`, `--app <slug>`,
`--writer app:<slug>|pipeline:<source>` (repeatable), `--crews`,
`--phase <id>` (repeatable). `run` also takes `--owner`, `--dry-run` and
`--yes`.

The phases are `repo`, `org`, `oltp`, `git-link`, `workspace`, `airhouse`,
`app`, `secrets` and — with `--crews` — `frontline`.

**`run` is safe to re-run**, which is the point: a half-finished standup is the
common case. It reads each phase before it writes and writes only what is
missing. It performs exactly two things — creating the org
(`POST /api/admin/orgs`) and provisioning or reconciling the workspace's
Airhouse tenant — and prints a checklist for everything else. It never
provisions the OLTP store (a billable project at a paid provider), never sets a
secret's value and never enrols a worker.

**It works one surface at a time.** `/api/admin` is refused while an
`oxyc assume` session is live, and the GitHub import that gives a workspace its
remote is an org-scoped route — so a standup crosses between staff and tenant
credentials twice. `plan` prints the stage boundaries; `run` refuses rather than
half-writing when an assume session is open.

**Exit codes:** `0` every phase looked at has landed, `9` one has not (as
`checks run` means it), `8` refused because an assume session is live, `2` the
invocation was wrong — checked before any request.

```bash
oxyc bootstrap verify poke-house --env dev --json \
  | jq -r '.phases[] | select(.landed=="no") | "\(.id)\t\(.next)"'
```

## Custom apps

```bash
oxyc publish [--env <e>] [--dir <path>] [--promote] [--build-only | --prebuilt] [--json] [--allow-function-lint] [--app-env <dev-handle>]
oxyc promote <app> [--from staging|dev-<handle>] [--build <id>] [--remove-schedule <fn>]… [--override-checks "<reason>"] [--no-wait] [--dry-run] [--yes] [--json]
oxyc rollback <app> --app-env staging|production [--to <build>] [--remove-schedule <fn>]… [--dry-run] [--yes] [--json]
oxyc init-ci [--app <org>/<app>] [--environment <name>] [--promote] [--force] [--no-register] [--setup-action] [--browser | --no-browser [--approver <email>] [--no-wait]]
oxyc proxy [--app <org>/<app> --app-env staging|dev-<handle>] [--port <n>] [--allow-writes] [--allow-events] [--yes]
```

**`publish`**, from an app directory, runs `oxy-app.json`'s build (default
`pnpm install`, `pnpm build`, output `out/`), bundles each declared Oxy Function
with `pnpm exec esbuild` into `functions/<name>.js`, resolves the project from
the target's public `build-config`, and uploads the bundle — to the **draft**
channel (staging). `--env` defaults to **production**; name it. Ship it with
`oxyc promote`, below. `--promote` still publishes and promotes in one request,
through the same server-side path, and the server answers it with a
deprecation warning: it shows nobody the plan. It meets the blockers `oxyc
promote` meets — confirm each production schedule it retires with
`--remove-schedule <function>` — and a blocker refuses the whole publish
(exit `6`, each blocker named with what to do): nothing lands, staging
included. With the app's second-person rule on, `--promote` is always refused:
publish to staging and have someone else promote.

- **The manifest** is read strictly: `oxy-app.json` is validated against the
  JSON Schema `@oxy-hq/sdk` generates from its `OxyAppManifest` type (the same
  check `oxyc validate` and `@oxy-hq/vite-plugin` make, in the same words). An
  error — a wrong type, a malformed `slug` or function name, a missing
  required field, a notification catalogue the server refuses — stops the
  publish before the build with exit `2`, listing every problem; a field the
  schema does not know is a warning, since the platform ignores what it does
  not read.
- **Identity**: `--org` / `--app`, then `OXY_ORG` / `OXY_APP`, then the manifest's
  `orgSlug` / `slug`, then an `apps/<org>/<app>/` working directory. `--org`
  takes a slug or a UUID. `--project` pins the workspace (and implies its org).
- **First publish**: an app the target does not know yet makes the
  build-config lookup 404. With a stored token, `publish` lists the org's
  workspaces: exactly one, and it publishes there, saying so on stderr;
  several, and it exits `5` listing them with their uuids beside the
  `--project <uuid>` to pass. Under trusted publishing (no token) it exits `5`
  with the two-step hint, as before.
- **Kit versions**: an app whose `@oxy-hq/sdk` or `@oxy-hq/vite-plugin` is more
  than one minor behind the versions this `oxyc` was built beside gets one
  warning per package before the build, naming the `pnpm add`. Read from the
  app's `package.json` (the installed copy when there is one); no network. The
  same read is sent as the upload's `sdk_version` field (the installed
  version, else the declared range's floor; left out when the app does not
  depend on the SDK), which the build's design-system check reads.
- **`--dir`** publishes a pre-built directory instead of building; functions are
  still bundled into it. **`--build-only`** stops after building and bundling —
  no credential, no network unless the org must come from `--project`.
  **`--prebuilt`** (with `--dir`) skips esbuild and refuses if a declared
  function's `functions/<name>.js` is missing. The pair splits CI so the job that
  runs package scripts never holds the credential.
- **Auth**: `OXY_TOKEN`, then the login cache — or, in a GitHub Actions job
  with `id-token: write` and neither set, the job's OIDC token. (A variable
  named with `--token-env` is the only source: unset, the publish stops.) Two exchanges are tried, in order, and the exchange happens last, after
  the build. First the general one (`/api/auth/oidc/exchange`, audience `oxy:<the deployment's host>`):
  a **trust policy** on a service account (see `init-ci`). Then, only when the
  deployment has no such route (404) or answers `no_matching_policy`, the app's
  own **registered publisher** (`/api/customer-apps/publish/oidc-exchange`,
  audience `oxy-publish`) — the registration every workflow written before trust
  policies relies on; it needs the org **slug**. Any other refusal is final: it
  names something wrong with the run, which the older path would only hide.
- **Provenance**: the checkout's `origin`, `HEAD` and branch (else `GITHUB_SHA` /
  `GITHUB_REF_NAME`) are recorded; a missing half or a dirty app directory is a
  warning, never a failure. The build id defaults to
  `$GITHUB_SHA-$GITHUB_RUN_ID.$GITHUB_RUN_ATTEMPT`, else random — a reused one is
  a `409`.
- `.env.local`, then `.env`, are read from the directory and its parents without
  overriding the environment. The server's warnings print on stderr; `--json`
  prints its result on stdout.
- **Function lint**: before the build, each declared function's source (and the
  relative imports it reaches) is checked for what the host refuses at the first
  call — a `ctx.*` call whose capability the manifest lacks, a global the isolate
  does not have, a `ctx.warehouse` / `ctx.tx` write outside `destinations`; before
  the upload, with the target's database list, an `upsert` or `ctx.tx` on an
  engine that refuses it and a customer-warehouse write with no
  `customerWarehouseWrites` reason. The rules are `validate`'s, below. A finding
  fails the publish with exit `1` and names the file, line, call and fix; if the
  target will not list the databases, the engine half prints one warning and is
  skipped. **`--allow-function-lint`** is the way past a false positive: every
  finding becomes a warning that names its rule — please open an issue with it.

**`init-ci`** does two things: writes the workflow, and registers the trust that
lets it publish.

*The workflow* is `.github/workflows/oxy-publish.yml` at the repo root: a
`build` job (no id-token) that runs `publish --build-only`, and a `publish` job
bound to a GitHub `environment:` (`--environment`, default `oxy-publish`) whose
only work is `publish --prebuilt`. `build` installs pnpm with
`pnpm/action-setup@v6` — the pnpm the repo root's package.json pins
(`packageManager` or `devEngines.packageManager`), with no `version:` of its
own, since the action refuses a second, different one; pnpm 12 when nothing
pins it — and both jobs run the Node in `.nvmrc`, else 26 (the template asks
for Node 22.13 or later). It warns when nothing pins pnpm, and when
`pnpm-workspace.yaml` approves build scripts only with `onlyBuiltDependencies`,
which pnpm 11 and later ignore (the build's install would fail with
`ERR_PNPM_IGNORED_BUILDS`; move the entries to `allowBuilds`). The publish job uses no third-party action: each
step runs `npx @oxy-hq/cli@<this version>` and `oxyc` exchanges the job's OIDC
token for itself, acting as the service account `--service-account <org>/<name>`
names — by default `<app's org>/deployer`. **Here, and only here, the account is
given by name:** `init-ci` is run by a person, looks the account's ID up as that
person, and writes the ID into the workflow with the name beside it as a
comment (`OXY_SERVICE_ACCOUNT: 3f25…3301   # acme/deployer`). When it cannot
look the ID up — nobody logged in, no such account yet — it writes a
`<service-account-id>` placeholder and says so; it never writes the name as
the value. A `--force` re-run that cannot look it up (a member may not list
the org's accounts) keeps the ID the existing workflow already names for that
same account instead. `--promote` makes the publish go live. **No `checks run` step is
written**, even when the manifest declares a check: the job's service-account
token is answered `403` on the check routes, which sit behind platform gates a
service account never passes, so the step could not succeed. The workflow
carries a one-line comment where it would be, and `init-ci` says so when it
writes one. Run the checks with a staff credential until `ci` tokens may.
`--setup-action` writes the same workflow around `uses: oxy-hq/setup-oxyc@v1`
instead, which exchanges once for the whole job. That action is not published
yet, so a workflow written with the flag cannot start until it is; `init-ci`
says so when it writes one.

*The registration* is a trust policy on that service account — this repository,
the workflow file, the environment — granted publishing this one app and
nothing else. When the account (the `deployer` account if none was named) or
the policy is missing, **an owner or admin of the org approves both once**, in
the browser or by device code (`--no-browser`, `--approver <email>`): the same
`/cli-auth` approval `tokens create` uses, for a `trust_policy`. The page shows
the org, the account (new or existing), the repository as GitHub names it, the
workflow, the environment and the one app it may publish, and the deployment
writes them **at the approval**, under the approver's session. **Nothing is
minted**: the CLI collects only what was written, and the account's ID goes
into the workflow. The person running `init-ci` need not be an admin: when it
may not list the org's apps or accounts it names the app by slug, and the
approver's deployment resolves it.

**With no one waiting at the terminal** — an agent in a Claude Code remote
session, a remote box — `--no-wait` (the default under `CLAUDE_CODE_REMOTE`)
asks, prints the link, writes the workflow with a placeholder and exits; add
`--approver <email>` and the admin is told by push, email and Slack. A later
`oxyc init-ci --force` collects the answer (with `--no-wait`, it checks once and
says if it is still waiting) and writes the account's ID. Because the approval
itself writes the rows, an answer nobody collects is not lost: a run that may
read the org's accounts finds them and asks nobody.

It is idempotent: a run that finds both in place asks nobody, and the deployment
reuses what is already there. A named account is never created, and must be
one of the app's own org — an account's grants never reach another org, so
`init-ci` refuses one. A service account's name is lowercase words joined by
single hyphens, starting with a letter, 2–40 characters.

Creating either row is still browser-session-only on the server: `init-ci`
never calls those routes with its token. When no approval can happen (declined,
a CI runner with nobody to approve, offline, a deployment that predates it,
`--no-register`), the workflow is still written and the command prints the
exact steps instead: re-running where a browser can open, where in the web app,
the `oxyc api` calls with every id it managed to learn filled in, and the older
`…/publishers` registration for a deployment without trust policies.
Registration never fails the command.

**`--app-env <dev-handle>`** moves one sandbox's build pointer instead of the
draft/live channel — see [Sandboxes](#sandboxes). It needs a staff credential
(never a publish token or OIDC) and is refused together with `--promote`: a
sandbox build goes to production only through staging — `oxyc promote <app>
--from dev-<handle>`, then `oxyc promote <app>`.

**`promote`** moves a build up one environment: staging's to production (the
default), or a sandbox's to staging (`--from dev-<handle>`). Nothing else —
production is never promoted, and moving it backwards is `rollback`. It asks the
server for the **plan** first and prints it: the build (commit, branch,
publisher, how long the source has served it), what the target serves now,
functions and production schedules that change, the migrations production
applies **before** it moves, and `required` secrets production has no value for.
Then it asks on a terminal (off one it needs `--yes`, else exit `8`) and acts,
sending the plan's build and `expect_current` back — `409 target_moved` if the
target moved in between. `--dry-run` stops at the plan. A plan with blockers is
refused before any act (exit `6`): `staging_never_served` (production only
serves a build staging has served), `validation_not_passed`,
`required_secrets_unset`, `schedule_removal_unconfirmed` — name each retired
schedule with `--remove-schedule <function>` — and `same_person_promote` (the
app requires a second person to promote, and you published the build; a
rollback to a build production served before is exempt). `--build` names an older build the
source served (publish id or UUID). Promoting the build already served is
`409 already_serving`.

**Where the app's org holds promotes on a build's checks**, a promote to
production does three more things. (An org without that gate sees none of
this: the plan carries no `checks`, and nothing below prints or waits.)

1. **The plan lists the build's checks**, in the dry run and before it asks:
   one line per check of the build's newest staging attempt, the required ones
   marked, then how many screens differ from production and whether a person
   has seen them, and the summary a model wrote, marked as a model's.

   ```text
     checks (attempt 2): failed
       ✓           Builds and validates       bundle valid
       ✓ required  Its checks pass            3 of 3 passed
       ✓ required  It loads, desk and phone   ready in 0.9s desk, 1.1s phone
       ✗ required  Follows the design system  assets/index.css:68 restates --card
       ✓ required  Every screen opens         14 screens, 0 errors
       ✓           What changed               4 of 28 screens differ
       4 of 28 screens differ · not seen by a person yet
   ```

2. **Three blockers come from the checks**, each followed by what to do next
   (and refused before any act, exit `6`, like every blocker):
   - `checks_not_passed`: a required check failed, could not run, or the build
     was never checked. Fix what it found and publish again (`oxyc checks show
     <app> --build <id>` prints each finding), or run the checks again from the
     app's Builds page.
   - `checks_running`: a required check has no verdict yet. `oxyc checks show
     <app> --build <id> --wait`, then promote again.
   - `changes_not_seen`: the app needs a person to look at the changed screens
     first. Open the app's Builds page, look, mark them seen, promote again.

   **`--override-checks "<reason>"`** promotes past those three and nothing
   else. It is for an owner or admin of the app's org (or Oxy staff acting in
   an assume session); a publish token, a CI token and a service account are
   answered `403 override_not_allowed`. The reason is kept in the audit log, so
   one under 10 characters is refused before any request (exit `2`), and the
   plan then shows `overridden` with it. The checks themselves stay as they
   are. The override is offered in the "next" line only when the plan says the
   caller may use it. A rollback is exempt from all three and takes no such
   flag.

3. **After the move it waits for production's own check.** The platform checks
   production once it serves the build ("Production opens after promote": every
   screen opened, against what production showed before). The command reads
   that attempt (`GET …/builds/{build}/checks?environment=production`) every
   5 s for up to 5 minutes, prints it as `checks show` would, and **exits `9`
   when it failed**, naming `oxyc rollback <app> --app-env production`. The
   move has happened either way: `9` says production serves the build and its
   check failed. `--no-wait` skips the wait. If no production check was
   started within 30 s (the app has it turned off), or none had a verdict in
   time, a warning says which and the exit is `0`. With `--json` the plan is
   printed once, after the wait, with `production_check: { state, attempt }`
   added (`state` is `passed`, `failed`, `running`, `none` or `unreadable`).

**Exit codes of `promote`:** `0` the move happened (and production's check
passed, was not waited for, or had no verdict in time), or `--dry-run`
printed the plan; `9` the move happened and production's check failed; `6` a
blocker, or a request the server refused (`target_moved`, `already_serving`);
`8` not confirmed; `4` not authenticated, or an override this caller may not
use; `2` a bad flag, including a reason under 10 characters.

**`rollback`** moves `--app-env` (staging or production; never a sandbox) back
to the build it served before its current one — twice swaps back — or `--to`
one it served earlier. Same plan, prompt and `--yes`. A rollback never reverses
a migration: the target's pending files are applied like any production move,
and the plan warns when the target predates files already applied. An unset
`required` secret only warns here (it is the emergency path).

Both need a staff credential: a publish token, a service account's and a sandbox
agent token are refused before any request (exit `2`). `--json` prints the
server's plan verbatim.

## Before a customer sees it

Five commands show what an app, or a change to it, does. They run on your
machine, from the app's directory, with no login and no deployment. The rows are
made up from the data model in the repository, so none of a customer's data is
read. **What the repository itself holds is real, and is shown as it is**: a list of
stores in the app's code, and the words the data model gives for a column (its
`samples`, or quoted in a description), so a real store can stand beside a made-up
amount. Look at a picture before you pass it on. The commands are for looking, never
a gate: staging and the [checks](#checks) decide what goes live.

What leaves the machine is what `first-user` gives to [your own Claude](#an-ai-does-the-customers-job-first-first-user),
and what npm is asked for: the tools below, and with `compare` the packages of the
old version, which your app's own install step fetches as it always does.

| Command | Shows | Takes |
| --- | --- | --- |
| `oxyc demo` | the whole app, with every button working | seconds |
| `oxyc demo --press` | what does not work when everything is pressed | one or two minutes, seldom more than five |
| `oxyc model check` | which screens a data model change breaks, and who reads a number it changes | 2 to 10 seconds |
| `oxyc compare` | every number that moved, old beside new | about a minute, up to four for a large app |
| `oxyc first-user` | what an AI trips over when it does the customer's job | 5 minutes, about $2.60 of your Claude plan |

The first run fetches what it needs from npm, once: DuckDB (114 MB), Postgres in
memory (25 MB), a browser driver (14 MB), the data model engine (2 MB). That takes `npm`,
also with the standalone `oxyc`. Pictures and walks through an app need a Chromium or
Google Chrome.

### Open an app on made-up data: `demo`

```bash
oxyc demo [--app-dir <folder>] [--today <date>] [--port <n>] [--no-open] [--no-build]
oxyc demo --shots <folder>
oxyc demo --press [--json]
```

**`demo`** builds the app and opens it in your browser with its tables and charts
filled. Every page says "Made-up data".

- **Its own functions run here**, on its own tables (its migrations, in a Postgres
  in memory), so Save saves until you stop the command. So does what a function
  adds to Airhouse with `append`, which refuses here what the platform refuses; what
  it does there with SQL of its own is only told. After a change in the code, start it
  again.
- **What was saved shows** where the data model reads the platform's copy of such a table,
  `oltp_<app>.<table>`: at once here, some time later on the platform. A view with SQL
  of its own over such a copy is made up whole, and does not change by a save.
- **The terminal tells as it happens** what a function logs, five lines a call, and
  every call that fails, with the reason in the platform's words: also one that the
  function did not wait for.
- **A sum and a decimal come as text**, as from the platform, so a page that adds two
  of them without `Number(…)` goes wrong here, too. From ClickHouse both are numbers
  here, but there the platform sends a decimal as text. Which columns are decimals is a
  guess.
- **Nothing leaves the machine.** Email, notifications, automations, AI and calls
  to other hosts are not made; the terminal says what a function would have sent.
- **It does not see a slip in SQL for the warehouse**: a table or a column that is
  not there gets made-up rows, too.
- **`--shots <folder>`** saves a picture of the screens the app links to, desk and phone:
  24 at most, or all that the manifest names under `checks.screens`, two of a kind, and it
  says how many it left. It exits `9` when a call of the app fails, when a screen breaks,
  stays empty or stands still, or when `oxyc publish` would refuse the app. A call that
  may have failed only for want of another host, or over a made-up row, is no fault: it is
  named under the tick, also when the page breaks over it. So is what a screen still waits
  for, a host that it did not get, and, when nothing else is said of the screen, an error
  that the page only wrote down. It does not read what a page says: an error box of the
  app's own gets a tick, with the call behind it named below.
- **`--press`** has a machine press what can be pressed and fill what can be filled,
  at a desk and then what only a phone has, and says what does not work, how to get
  there and why:

```
Order plan on made-up data: pressed 2 things on 2 screens in 7 s, and found 1 that does not work
  ✗ /notes › New note = Sample 2 › Save
      save-note failed: HostError: ctx.oltp: exec: cannot bind a number to parameter $2, which
      Postgres inferred as `numeric`. Bind it as text and let Postgres cast — write
      `$2::text::numeric` in the SQL and pass a string. (functions/save-note.ts:8)
      picture  ~/Library/Caches/oxyc/press/corner-shop-order-plan/press-1.png
```

  It exits `9` when something does not work, or when `oxyc publish` would refuse the
  app, and `1` when nothing could be pressed. What only a person can judge stands apart
  with a `?` and changes no exit code: a box that goes back to what it was, a save that
  a made-up row may have stopped, a function that says no while the page says nothing, or
  that was refused something and answers well all the same, a Delete or a Close after which
  nothing changes that one can see, an answer that never came, an error that the page only
  wrote down (but not beside a call that failed or a script of another host, which it may
  be about).
  "Nothing broken" is not a proof: it sees that a save fails, not that a number is
  wrong. It presses each thing once. Of the keys it uses only Tab, to leave a field, and
  Escape, to shut what lies over a thing: what Enter does in a field it does not see. What
  it left out it names: of things made alike it presses a few, and after five minutes, or as
  many screens as `--shots` opens, it stops, and only looks once more at what went wrong. It
  ends with what could not be made up, such as a migration that does not run here: a save
  may fail for want of it. `--json` holds all of it.

A demo has no rooms (websockets), and lists that an app keeps as JSON, such as the
questions of a form, stay empty; the terminal names them. A file of the app that itself
imports from another host does not load here, and counts as broken.

### What a change to the data model breaks: `model check`

```bash
oxyc model check          # which screens will fail, and which numbers you changed
oxyc model check --open   # the same as a picture
```

It holds your folder against `origin/main` and puts what every app asks, read out
of its source, to both versions with the platform's engine, as it is on npm
(`airlayer` 0.4.0; the platform itself runs a newer build of it):

```
Will fail
  Order plan                                                         apps/order-plan/page/main.js:47
    asks for `stock_on_hand.units_on_hand`: no such field in `stock_on_hand`
    did you mean `stock_on_hand.on_hand`?

Reads a number you changed
  units_sold                                                  semantics/views/item_sales.view.yml:27
    units_sold, filter  + {{item_sales.is_return}} = false
    → Order plan · main.js: not touched by this branch
```

- When `origin/main` has commits that your branch does not have, git puts the two together
  first, as a merge would. That takes git 2.38 or newer, and leaves your files, your index
  and your branches as they are.
- It exits `9` when something that works now will fail, or when the platform would
  refuse the data model as a whole. What only has to be shipped or run in the right
  order is said and leaves it at `0`: "Ship the data model first", "Fails until the new
  build is live", "Fails until new SQL has run".
- It follows a number into the SQL that fills its table: a changed formula there, and
  a column that the new SQL leaves out. A file it cannot follow it names.
- Questions are read out of the source. One put together while the app runs, or by a
  hook that is handed to a function, may be missed. What it could not read whole it says.
  `@/...` is the app's `src` or its own folder. Another alias is followed when one file of
  the app ends like it (`@data/sales` is `src/data/sales.ts`), also when it means a file of
  that name outside the app. A file that asks and that no import was found to lead to, such
  as one behind `import.meta.glob`, is named, or the file it asks through is. Not named: one
  outside the app, and one in a file or folder at the top of the app that nothing else is
  taken from.
- An app that moved is known again by its `slug` and `orgSlug`, or without a slug by the
  name of its folder. With a new one, what fails already is told as new.
- Not checked: SQL that an app writes itself, what monitors, agents, automations, the
  metric tree and the world model ask, and the warehouse's own columns and types.
- `--against <version>`, `--json`.

### See which numbers a change moves: `compare`

```bash
oxyc compare                    # this folder, against where your branch left origin/main
oxyc compare v1.4 my-branch     # any two commits, tags or branches
```

**`compare`** opens the old and the new version of the app beside each other on
the same made-up data, so a number that differs was moved by the change. It builds
the app in your folder, as you do, writes nothing else there, and reads a copy of the
pages: an `oxyc demo` or another `compare` in the same folder does not disturb it.

```
Order plan
  Order qty   50 of 54 lower   CS-1021  672 → 540    CS-1009  492 → 372    +48
  To order                     $67,346 → $55,568
  117 numbers are the same
```

- **The report is one HTML file** to attach to the pull request, with what differs marked.
- **It opens every tab**, also a tab in a tab, and of a list the choice that is on and the
  first two others. What stands inside a form, lists and tabs, it leaves as it is, and
  does not say so. A menu it opens only when one version shows something that the other
  lacks. On a screen with more than 20 views the tabs in its tabs stay shut.
- **It says what it did not see.** Under `not opened` it counts folds, menus, rows that
  open, longer lists and next pages, and names the screens where two tabs or lists together
  may show more, as it presses one at a time: look there first when a number should have
  moved and none did. It names data that only one version asks for, and changes in a view's
  own SQL (`oxyc model check` looks at those). It reads words and numbers, also those in a
  box; a colour, a picture, a tick, a place on the page or the order of rows it does not.
  A number that stays while a tab changes may be told twice, when its card has a name in one
  of the tabs only.
- **Cards with the same tabs** are held against each other by their headings, and without
  one by their order.
- **The old version is built with your settings**: the `.env` files that git ignores, beside
  the app and at the root, are copied to it, in the cache, in a folder that only you can
  open. An app whose build reads a submodule cannot be compared with an earlier commit.
- It keeps the three old versions used last. `oxyc cache clear` drops them, with those
  settings.
- It exits `0` whether or not something moved, and `9` when the new version stops at a
  screen that the old one opens, or at a new one. Stopped with Ctrl-C it exits `130`, and
  leaves no copy of the pages behind. `--json` is for a machine.

### An AI does the customer's job first: `first-user`

```bash
oxyc first-user --job "You buy the stock for a shop. Decide what to order this week, from whom, and how many."
```

Your own Claude Code uses the app twice, side by side, as somebody who has never
seen it. It gets a picture of the screen after every move, and never the code. You get
at most three points, each with the place on the picture and the AI's own words; a
second, fresh session has held every point against its picture. What it dropped is in
the report with the reason, and every step of both runs can be played.

What fails in the app's own code stands first, with the reason and the file. When
the job was not done, the first line says so, with the AI's own reason: that can
lie in the made-up rows as well.

**What goes to Claude, as you**: pictures of the screens; in words what a picture does
not show (up to 40 choices of a list it opens, what a browser box says, the name of a
file it saves); the job and the app's name; to the second session also the points, the
app's own tables with all their columns, the names, words and formulas of the data
model's columns that its code names, what could not be made up, and why a call failed.
Those two can quote the app's SQL, and what the database or the build says of it. Claude
Code adds your e-mail address.

- The first `--job` is kept in `first-user.md`. Say what has to get done, not how
  the app works: the sentence decides where it looks.
- It has no file to give. A job that cannot begin without one ends after a step or two, for cents.
- The price at the end holds every session, but not one that was stopped for time: what
  that one cost is not known. When Claude gives no answer, its own reason is passed on.
- `--runs 1` to `4`; `--screen desk` or `phone` (in turns without it); `--today 2026-12-08`;
  `--model`; `--json`.
- It needs Claude Code 2.1.221 or newer, signed in.
- It is an AI on made-up rows, not your customer: a person decides. The exit code
  is `0` with points, too.

## App events

```bash
oxyc events ls [org] [--json]
oxyc events show <event-id> [--chain] [--json]
oxyc events find <type> --key <key> [--app-env <env>] [--json]
oxyc events tail <org>/<app> [--app-env <env>] [--json]
oxyc events dead <org>/<app> [--app-env <env>] [--json]
oxyc events redeliver [<event-id>] [--to <app>/<fn> --status dead|expired|held [--since <t>]] [--dry-run] [--json]
oxyc events replay <type> --since <t> [--until <t>] --to <app>/<fn> [--app-env <env>] [--dry-run] [--json]
oxyc events resync <org>/<app> <function> [--app-env <env>] [--backfill] [--dry-run] [--json]
oxyc events discard --until <t> [--type <type>] [--to <app>/<fn>] [--yes] [--json]
oxyc events purge <type> [--key <key>] [--before <t>] [--yes] [--json]
```

Staff commands over an org's app events (the org's `app_events` flag).

**`ls`** lists every event type with its publisher and each listener's health,
stuck ones first. A second block, **Table subscriptions**, lists each function
that runs on a table (`on: { "table": "<database>:<schema>.<table>" }`): the
table, listener, environment, state (`active`, `BEHIND HORIZON`, `BROKEN` or
`PAUSED`), the cursor (the last snapshot delivered), the table's newest snapshot,
the lag in snapshots, and, for a state that needs a person, why. `--json` prints
the server's reply, with the same rows as `tables`; an older server has none.

**`resync`** is the way out of every table state. It moves each table the
function watches in `--app-env` (default production) to the newest snapshot, so
what changed meanwhile is **skipped, not replayed**; it clears `behind_horizon`
(the cursor's next snapshot was expired), `broken` (a column of the table was
removed, renamed or retyped) and `paused` (the circuit breaker stopped a
subscription that ran above a sustained rate). `--backfill` then runs the
function once with an event whose `data.backfill` is `true` and which carries no
rows, so it can re-derive what it keeps from the whole table. `--dry-run` prints
where each cursor would move and changes nothing. It also forgets the columns
the watch held as its contract, so a column removed on purpose stops being a
break. Audited.

## Apps

Read-only except `domains add | verify | remove`, `pause | resume` and `discard-held`: every other
request these make is a GET, against `/api/customer-apps/**` (the app-admin role). `<app>` is
`<org-slug>/<app-slug>` or an app UUID.

```bash
oxyc apps list [--org <slug>] [--published | --draft] [--builds] [--json]
oxyc apps show <app> [--json]
oxyc apps builds <app> [--json]
oxyc apps health [<app>] [--needs-attention] [--json]
oxyc apps usage <app> [--json]
oxyc apps drift [<app>] [--org <slug>] [--dir <path>] [--refresh] [--json]
oxyc apps domains [list] <app> [--json]
oxyc apps domains add <app> <domain> [--json]
oxyc apps domains verify <app> <domain> [--json]
oxyc apps domains remove <app> <domain> [--json]
oxyc apps pause <app> [--reason <text>] [--function <name> [--schedule-only]] [--for <duration>] [--json]
oxyc apps resume <app> [--function <name> | --discard-queued] [--json]
oxyc apps pauses <app> [--json]
oxyc apps discard-held <org> [--json]
oxyc apps failures [--org <slug>] [--app <app>] [--since <duration>] [--json]
```

- **`list`** — every app you can see, across organizations, walking the paged
  registry to its end. `STATE` is `live` when the app has a published build and
  `draft` when it has none. `SOURCE` is the repository the app is *registered*
  against. `--builds` adds the live build's id, the repository and commit it was
  built from, who published it and when — one extra request per app, six at a
  time. `--json` rows also carry the server's `verdict` and, for a published
  app that was measured, `availability`: request success over six windows and
  the burn verdict. An absent `availability` means "not read", never healthy.
- **`show`** — one app on one screen: the registry row, the live build, the
  draft build when it is newer than the live one, deployment integrity,
  availability, and the 7-day usage summary. `last promote` is when the promote
  or rollback action was last used; `oxyc publish --promote` does not update it,
  so it can be older than the live build. Availability is the registry row's
  reading, not a request of its own: with none, `show` prints `no reading`, and
  it is never in `failed`. `--json` has the registry row under `app` and its
  `availability` (or `null`) under `availability`.
- **`builds`** — the build history, newest first. `CHANNEL` marks the build each
  channel points at: `live`, `draft`, or both for one build.
- **`health`** — with no argument, the fleet table (published apps only):
  `down`, `degraded`, `not_measured`, `quiet` or `operational` per app, with the
  totals on stderr. `--needs-attention` keeps the first three. With `<app>`: the
  deployment-integrity checks, the availability windows, and the browser errors
  of the last 24 hours.
- **`usage`** — the 7-day summary, the visitors, and the tracked events by name.
- **`drift`** — see below.
- **`domains`** — see [Custom domains](#custom-domains).
- **`pause`** / **`resume`** — hold or release an app's Oxy Functions
  (`PUT …/functions-access`, or `…/functions-access/<function>` with
  `--function`). A held function answers `503 FunctionsPaused` and nothing runs.
  `--reason` is required for a function and optional for the app (it goes to the
  audit log). `--schedule-only` (needs `--function`) holds only the function's cron
  fires; a person or a webhook can still run it. `--for 30m|2h|1d` sets an `until`
  after which the pause lapses by itself. `resume` is the same route with
  `paused: false`. While paused, the app's (or the function's) queued runs wait;
  `resume` starts them. `resume --discard-queued` (the whole app only) drops the
  runs the app pause held instead: each ends `cancelled`, is not retried, and the
  line says how many. A run already running, or one another pause still holds,
  is left alone.
- **`discard-held`** — platform staff: drop the queued runs the org kill switch
  `pause_app_functions` holds for `<org>` (a slug, or an org id), while it holds
  them (`POST /api/admin/internal-jobs/org-pauses/{org_id}/discard`). The org
  stays paused; turn the flag off for it afterwards (`oxyc flags rules
  pause_app_functions --remove-org <org>`). An org the switch does not hold is a
  404 (exit 5).
- **`pauses`** — the app-level pause (with its note) and one line per paused
  function: scope, reason, who, since, until.
- **`failures`** — function failures across the fleet in one table, worst first:
  failures, app, function, last failed, error kinds, a `PAUSED` mark and the
  first line of a sample error, then a total line. `--since` is `30m`, `6h`,
  `2d` … (default `24h`, at most `7d`); `--org` or `--app` narrows it. A note
  says when the server capped the list at 200 groups.

Times are UTC. `--json` prints one document on stdout; a table goes to stdout and
the count line to stderr.

**An empty result and a failed request are different answers.** No apps, no
builds, no errors recorded: the command says so and exits `0`. A request that
failed exits with the code its status maps to (`4`, `5`, `7`, …). Where a
command makes several independent requests (`show`, `health <app>`,
`list --builds`, `drift`), it prints what it did read, marks what it did not as
`NOT READ` (`"failed": […]` / `live_build_error` in `--json`), and then exits
non-zero. These commands report state: a failing health check, a `down` app or
a drifted app is an answer and exits `0` — read it from the output.

The health route answers **503 with its report** when a check fails; `oxyc`
prints that as a failing report, not as an outage.

### Custom domains

Serve an app on a domain the customer owns (`app.acme.com`) instead of its Oxy
subdomain. `<domain>` is a bare host name; `verify` and `remove` find the row by
that name (case-insensitive), so you never handle the domain's id.

```bash
oxyc apps domains acme/store                         # list (the default verb)
oxyc apps domains add acme/store app.acme.com        # then create the two DNS records it prints
oxyc apps domains verify acme/store app.acme.com
oxyc apps domains remove acme/store app.acme.com
```

- **`list`** — each domain's `STATUS` (`pending` or `verified`), its URL and
  when it was last checked. For every `pending` domain it prints the DNS records
  to create — a `CNAME` from the domain to the deployment's target (a note to
  ask Oxy ops when the deployment has none configured) and a `TXT` ownership
  record — plus the checker's last error, if any.
- **`add`** — registers the domain as `pending` and prints the same two records
  and the `verify` command to run next. A malformed name is `400
  invalid_domain` and a duplicate `409 domain_exists`; both exit `6` with the
  server's message.
- **`verify`** — checks DNS now. `verified` prints the URL and exits `0`. Still
  `pending` is **not** success: it prints the records again and the checker's
  reason, and exits `1` — DNS may not have propagated, so re-run it. `409
  domain_taken` (another app already serves the domain) exits `6`.
- **`remove`** — stops serving the app on that domain. A name the app does not
  have exits `5` and deletes nothing.

`--json` prints one document on stdout: `{app, app_id, domains, cname_target}`
for `list`, and `{app, app_id, domain, cname_target}` for `add` and `verify`
(`verify` still exits `1` while pending).

### `apps drift`

Compares what is live against source on **this machine**. For each app it takes
the live build's recorded repository and commit, finds a local checkout of that
repository (the ones `oxyc repos` and `oxyc path` report, or `--dir`), finds the
app's directory by the `oxy-app.json` whose `slug` and `orgSlug` match — at
`<app>/oxy-app.json` or `<app>/public/oxy-app.json`, never by folder name — and
counts the commits on the checkout's **current branch** that touch that
directory after the published commit.

| Result | Meaning |
| --- | --- |
| `in sync` | no commit on the current branch touches the app directory after the published commit |
| `N commits ahead` | that many do; they are listed |
| `unknown — <reason>` | the comparison could not be made |

`unknown` is never reported as `in sync`. Its reasons (`reason` in `--json`):

| `reason` | |
| --- | --- |
| `not_published` | nothing is live |
| `source_unrecorded` | the live build records no repository or no commit |
| `repo_not_checked_out` | the repository is not on this machine — clone it, or pass `--dir` |
| `commit_not_in_checkout` | the checkout does not have the published commit — `git fetch` there |
| `app_dir_not_found` | no tracked `oxy-app.json` declares this `slug` and `orgSlug` |
| `app_dir_ambiguous` | more than one does |
| `commit_not_on_branch` | the published commit is not an ancestor of the checked-out branch |
| `working_tree_dirty` | the app directory has uncommitted or untracked files |
| `git_failed` | `git log` or `git status` failed in the checkout, so the comparison could not be read |
| `request_failed` | the builds request failed (the command then exits non-zero) |

It runs read-only git commands and nothing else: it does not fetch, check out,
or refresh the index. The answer is therefore about the checkout as it is on
disk — a branch that is behind its remote reports fewer commits than the remote
has. With no `<app>`, every published app is compared, and `--dir` applies to
the apps whose source repository is that checkout's `origin`; with `<app>`,
`--dir` is used whatever its remote is.

An app published to two organizations from one directory (a staging org and a
production org) matches the manifest for only one of them; the other reports
`app_dir_not_found` and names the manifest it found with the other `orgSlug`.

## SDK upgrades

```bash
oxyc sdk upgrade <version> [<app>...] [--org <slug>] [--skip <app>] [--dir <path>] [--jobs <n>] [--no-open] [--dry-run] [--json]
```

Moves `@oxy-hq/sdk` to one version in many apps and says which of them still
work. It runs **on this machine only**: nothing is committed, pushed or
published, and every request to the deployment is a GET.

There is no list to keep. The deployment says which apps are live and which
repository and commit each live build came from; the repository's `oxy-app.json`
files say which folder. With no `<app>`, every live app you can see is taken.

1. Clones each repository into `~/.oxyc/sdk-upgrade/<version>/repos/` (or
   `--dir`), never into a checkout you already have. A folder inside a pnpm
   workspace is refused: pnpm would install that workspace instead.
2. Changes the one line in each `package.json`, keeping `^` or `~`, and installs
   exactly `<version>`, not the newest one that range allows.
3. Runs the app's `typecheck` and `test` scripts and its build, in UTC, and
   bundles the functions its `oxy-app.json` declares, as `oxyc publish` does.
4. Runs each step that failed again on the unchanged code, in `before/`, with the
   SDK it had: the one its lockfile holds, or else the version `package.json`
   names.
5. Opens each app that builds in headless Chromium, once built from the
   unchanged code and once with the upgrade, and compares the two.

A step that fails only with the new SDK, the install aside, is run once more: a
busy machine fails a test with a time limit too. If it passes then, it counts as
passed, and `failed_once` on that step keeps what it said the first time.

| `status` | Meaning |
| --- | --- |
| `ready` | every step passed |
| `ready_untested` | every step passed, and the app has no `test` script |
| `broken_by_upgrade` | a step fails with the new SDK and passes without it |
| `failing_before` | a step fails with and without it |
| `failed` | a step fails, and whether the upgrade did it is not known: it could not be run without the upgrade, or the new SDK did not install |

An install that fails is always `failed`, also when the old SDK installs: that one
is in the lockfile and often on this disk already. The network, a release-age rule
or an `overrides` entry of the repository stops the new one with nothing wrong in
the app. `why` quotes pnpm.

An old failure can hide a new one: a typecheck with one old error fails either
way. For a step that fails both times, `new_errors` on that step quotes the first
errors that are only there with the new SDK.

**What opening an app finds.** Both builds are served on `127.0.0.1` with no
data: every API call fails, and the browser can reach nothing else. The screens
are the manifest's `checks.screens`, or else the root page and what it links to,
hash routes (`#/orders`) included, at most 30, each at desk and phone width.
Nothing is clicked.

- A screen that comes up blank, does not load or throws **only with the new
  SDK** fails the step `open`.
- A screen that looks or reads differently is **not** a failure, since an SDK
  may change its look on purpose. It is listed in `screens.changed` with the
  paths of both pictures and of the pixels that differ, under `screens/`. A
  person looks at them. Under 0.1% of the pixels is not listed unless its text
  changed too: one small icon can go unnoticed. `open.log` has the count for
  every screen.
- A picture is as tall as the page. What an app scrolls inside a panel is
  compared by its text only.
- `screens.not_opened` counts the screens the app names that were not opened.
  `screens.unjudged` lists the ones that could not be compared, such as a screen
  that draws nothing without a server, or one the unchanged build had no time
  left for. `screens.compared` is `false` when the
  unchanged code does not build.

This step needs Playwright, and the command stops before it clones anything when
there is none: `npm install -g playwright && playwright install chromium`.
`--no-open` goes without the step; `screens` is then `null`, and so it is for an
app that does not build.

**It runs the repositories' own code, as you.** Their install, test and build
scripts can read any file you can, your stored `oxyc` login included. Run it only
on repositories you would run `pnpm install` in yourself. To keep a login from
being used by accident, a step inherits no `OXY_*` variable and none named like a
token, a secret, a password or an API key (the package registry's stay), and an
`oxyc` it starts is not signed in.

An app that is left alone is listed with its `reason`: `not_published`,
`source_unrecorded`, `asked_to_skip`, `app_dir_not_found`, `app_dir_ambiguous`,
`no_sdk`, `sdk_declared_elsewhere` (`catalog:`, `workspace:`) or `already_there`:
the SDK it has is that version or a newer one. `from` is that SDK: the one the
lockfile holds, which can be far past where the range in `package.json` starts.

**`other_sdks`** names the packages of the same repository that ship inside the
app and stay on another SDK. The command changes the app's `package.json` only,
since other apps may use that package too. Change it there yourself and run the
command again, or the app may ship two SDKs.

**`unreleased_files`** counts the files, the app's and those of such packages,
that differ between its live commit and the default branch. The upgrade starts
from the default branch, so publishing it ships those too. `null` means the live
commit could not be read.

**`clones`** says which commit of each repository was tested and how many newer
ones its default branch has; `null` when GitHub could not be asked.

**A passing run is not proof that nothing broke.** It knows what the app's own
checks know and how its screens look with no data in them. A wrong number, or a
button that no longer does anything, passes.

**It installs with pnpm.** An app that keeps `package-lock.json` instead ends up
with a new `pnpm-lock.yaml` and an unchanged `package-lock.json`. Run
`npm install` there and leave the pnpm file out before you commit. pnpm 11 and
newer refuse a dependency's install script that nobody approved, so such an app
can read `failed` with them (`ERR_PNPM_IGNORED_BUILDS`). For an SDK less than a day
old they also add a `minimumReleaseAgeExclude` entry to `pnpm-workspace.yaml`.

To fix an app, edit it in the `path` the report names and run the same command
with that app: the clone is kept as you left it, and the fix is tested whether you
committed it there or not. Delete the clone to start over.

The report of the last run is also in `report.json` beside `repos/`, every step's
output in `logs/` (`open.log` says what each screen showed). Exits `9` when an
app is not ready or a repository could not be cloned.

## Checks

```bash
oxyc checks run <org-slug>/<app-slug>   # or an app UUID
oxyc checks run acme/dashboards --json --timeout 60
```

Runs every function the app declared `"check": true` (in `oxy-app.json`), one
POST per check to start its run, then polls each run to a terminal status —
`done`, `failed`, `cancelled`, or a client-side `timed_out` past `--timeout`
seconds (default 300, per check). A check **passes** when its run finishes
`done` and its answer does not parse to an object with `ok: false`.

Human mode prints one line per check to stderr as it lands (`✓ canary 4.1s` /
`✗ canary failed: <reason>`), suppressed by `--quiet`. `--json` prints one
object to stdout instead:

```json
{ "app": "acme/dashboards", "appId": "…", "checks": [{ "name": "canary", "runId": "…", "status": "done", "passed": true, "durationMs": 4123 }] }
```

**`--browser`** also loads the app's page in headless Chromium and proves it
mounted: the platform runtime's `oxy-app-ready` beacon fires, nothing on the
page throws, and `--expect-selector <css>` (optional) becomes visible. With
`--app-env` the page must also report that environment and the build it serves
(`oxyc env show`'s `build_uuid`) in `window.__OXY_APP__`. The credential and
`X-Oxy-App-Env` ride only on requests under the app's own base path
(`/customer-apps/<org>/<app>/`: the document, assets, beacon and `/fn` calls).
The rest of the deployment's API is on the same origin, and the code under test
is often a build someone else published, so its `/api/…` calls go without the
credential, as an anonymous visitor's would. The result is one more entry in `checks[]`, with `"kind": "browser"` and
the `/fn` calls the page made. Playwright is not a dependency: it is resolved
from the working directory (`playwright`, `playwright-core` or
`@playwright/test`), so run it where one is installed. The page loads as a
user, so a publish, service-account or CI token is refused before any
request. A **sandbox agent token** is the exception, in its own sandbox: the
server lets it load that sandbox's page on this path URL, with the bearer and
`X-Oxy-App-Env: dev-<handle>` and no cookie. It still needs `--app-env
dev-<handle>`. `oxy_checks_run` takes the same two options as `browser` and
`expectSelector`, and returns the same document.

```bash
oxyc checks run acme/store --app-env dev-a1 --browser --expect-selector 'main'
```

**Auth** follows the same rule as `oxyc api`'s bearer surface, with one
difference: `checks run` talks to `/api/customer-apps/**`, which is not the
`/external/api/*` surface, so a configured API key is sent explicitly as
`X-API-Key` only when **no bearer resolves** — never both. A bearer from
`oxyc login` (or `--token-env`) always wins when one is present.

**In CI, nothing is stored.** With neither a token nor an API key set, a job
holding `id-token: write` signs itself in from its GitHub OIDC token — the same
two exchanges `oxyc publish` tries, in the same order: a service account's
trust policy first, the app's registered publisher second — and drives
`/api/customer-apps/**`, the same three routes a person's credential uses. A
service account's token (`oxy_sat_…`, `oxy_ci_…`) or a publish token set in
`OXY_TOKEN` is used without minting. What differs is the app lookup: a
personal token or a session can list apps to resolve
`<org>/<app>`; a machine credential may not, so it names the app by UUID or
through its own grants. `OXY_API_KEY` is read **before** OIDC here: a job that set one has said
which credential it means.

The app id comes from the credential where it can. The publisher exchange
returns it, so `<app>` must be `<org-slug>/<app-slug>` on that path (a UUID
names an app it cannot verify a publisher for). A service account's token names
the apps it may publish, so a slug resolves against its own grants — and when
it cannot, the publisher exchange is tried before asking for a UUID.

What that credential may do is deliberately small, and enforced server-side
rather than by the client. An app-scoped token is **confined to its app**: it
reaches `/customer-apps/{its own id}/…` and the upload, and answers `404` for
everything else on that surface — another app's id, the registry listing, and
the fleet-wide rollups. That is the same answer an out-of-scope App Operator
gets, so it cannot learn which apps exist. Within its app it may publish, read,
and run a function **the manifest marks `"check": true`**; a function without
the flag is `403`. The
argument for allowing the run at all is narrow: a token that may publish
arbitrary code to an app can already cause anything that app can, so running
that app's own declared checks adds nothing. It would stop being true the moment
it admitted any function.

**A check runs against the app's live build** — the server resolves
`published_build_id`, else `draft_build_id`, for the pre-flight lookup and for
the execution alike. So `checks run` after a plain `oxyc publish` verifies the
*previously promoted* code, not the draft just uploaded. (`oxyc init-ci` writes
no checks step at all today: a service account's `oxy_ci_` token is answered
`403` on these routes — the token's scope admits them for its own app, and the
routes' platform gates then refuse a caller with no platform standing.) **With
`--app-env`**
it runs against that environment's own build instead — a sandbox's own
publish, or staging's — and the report gains `environment` and each check's
`invocationId`; the publish-token and OIDC paths are unchanged and work only
against production, since every non-production operation needs a staff
credential (see [Sandboxes](#sandboxes)).

With a publish token (`oxypublish_…`), `<app>` must be the **UUID** — resolving
a slug means listing every app, which such a token may not do. A service
account's token takes either: the UUID, or a slug it can match to one of its
own app-publish grants. The publisher exchange needs no id at all (it returns
it) but does need `<org-slug>/<app-slug>`, since it is registered by slug.

**Exit codes:** `0` every check passed; `9` (`CHECK_FAILED`) at least one check
failed or timed out; `1` the app declares no checks; `5` the app was not
found; `4` no credential resolved, or the API rejected it (401/403 — an
expired API token, or a removed legacy API key, reads this way, not as a
missing one); `2` a bad
`--timeout`, or a slug where the credential needs a UUID; `7` (`UNAVAILABLE`)
the deployment answered the OIDC exchange without an `app_id`, meaning it
predates trusted checks.

### A build's promote checks: `checks run --build`

```bash
oxyc checks run <app-id> --build <build> --attempt <n> --report --env dev
oxyc checks run acme/store --build 9087d7b --report --json   # a person, by hand: the newest attempt
oxyc checks run <app-id> --build <build> --attempt <n> --environment production --report   # after a promote
```

Every build that reaches an app's staging gets its checks (the ones `checks
show` prints, below): four of them everywhere, and two more where the app's
org holds promotes on its checks. The platform keeps the rows and the console;
a runner drives them with this one command. The platform starts that runner
itself, a GitHub Actions run per attempt
(`.github/workflows/custom-app-build-checks.yaml`), and a person may run the
same command by hand. The command runs **only what the claim leaves open**, so
an attempt with four checks is driven exactly as before.

`--build` is the build's row id or its `build_id`; `--attempt` is which attempt
of its checks, the newest when absent. **`--report` is required**: this mode
writes verdicts to the platform, and without the flag it refuses before any
request (`checks show --build` is the way to read them).
**`--environment`** is `staging` (the default) or `production`: a build has
staging attempts, and, once a promote moved production to it, production
attempts with one check of their own (below). What a staging attempt does:

1. **Claims** the attempt (`POST …/builds/{build}/checks/claim`), naming the
   runner: the GitHub Actions run and its link, or "run by hand". The platform
   keeps that name only from its own checker; anyone else's run is stored as
   "<who>, by hand" from who the platform knows them to be, and each of their
   reports is audited. The platform
   then writes **Builds and validates** and starts the build's `"check": true`
   functions. An attempt whose every check already has a verdict answers `409
   attempt_closed`: the command says nothing is left to check and exits `0`.
2. **Its checks pass** is the platform's verdict. The command asks for it every
   2 s (`POST …/checks/functions/settle`), for at most 6 minutes, while it
   does the next step.
3. **It loads, desk and phone**: headless Chromium opens the build's staging
   page at 1440x900 and 390x844, one fresh context each, and waits up to 30 s
   for the runtime's `oxy-app-ready` beacon. It fails on a navigation error, a
   page served by another environment or another build, no beacon, or an
   uncaught page error; a failed request, or one the check refused to send
   (below), is a warning. The verdict is written at once (`POST
   …/checks/report`).
4. **Follows the design system**: the build's `index.html` and CSS (`GET
   …/checks/stylesheets`) go through the SDK's theme guard, the one
   `@oxy-hq/sdk/testing` gives an app's own tests, read as built CSS. Any
   finding fails the build, and so does an SDK below the platform's floor; a
   build with no recorded SDK version and a clean guard is `skipped`. Written
   at once too, so the console fills in as each check finishes.
5. **Every screen opens** (`smoke`, where the attempt has it): each screen of
   the build at 1440x900 and 390x844, held to the rule step 3 holds the root
   to. The screens are the ones the build declares (`checks.screens` in
   `oxy-app.json`, app-relative paths, `""` the root, each with the query it
   was declared with: `?module=waste` is opened as written and named so in
   the detail and in its files); a build that declares
   none has its root page's links read once it is ready: every same-app `<a
   href>` target, each once, query and hash dropped, the root first, at most
   the claim's `limits.screens` (30). **Nothing is clicked**, a link that
   downloads or points at a file is no screen, and a `fn/` path is never
   opened. One browser for the check, one fresh context per viewport, the two
   viewports side by side. The summary reads `14 screens, 0 errors` or `2 of
   14 screens have errors`; the detail says whether the list was `discovered`
   and how many screens the cap left out. Each opened screen's links are read
   at desk width too, and the detail names the screens of the app they point
   to that the list does not hold (`screens_unlisted`, the first 50, and
   `screens_unlisted_total`): none of them is opened, and `oxyc checks show`
   and the app's Builds page say how many, so "every screen" is never read as
   more than the list. Reported as soon as staging has been opened, before
   production is.
6. **What changed** (`changes`, where the attempt has it): each of those
   screens is pictured on staging and on production (the full page, cut at
   4,000 px tall, animations off, once its requests have gone quiet and its
   fonts have loaded), and the two pictures are compared pixel by pixel
   **inside that browser** (a canvas in a blank page; no image library). A
   pixel differs when a channel differs by more than 3 of 255; `ratio` is the
   share of differing pixels, and a screen is `changed` past `0.001`, or when
   the two pictures' sizes differ. The check **passes whenever it ran** (it
   informs; `4 of 28 screens differ`) and is `skipped` when production serves
   nothing, or this same build. The staging pictures are the ones taken in
   step 5: staging is opened once.

   The evidence is kept **on the platform** (`PUT …/checks/files/{name}`),
   never on the runner's disk and never in its log:
   `shot-<environment>-<slug>-<viewport>.png` for both pictures of every
   screen, `diff-<slug>-<viewport>.png` where it changed, and for a changed
   screen `text-<environment>-<slug>-<viewport>.json` (`{"text": …}`, the
   page's visible text, at most 4,000 characters), which the platform's
   advisory notes read. `<slug>` is the path with `/` as `--` and the root as
   `root`, lower-cased, any other character as `-`. Once per attempt,
   `css-digest.json`: the declarations of the build's CSS that set a literal
   colour or a font size (`{"rules": [{"file", "selector", "within"?,
   "declarations": ["color: #1a1a1a"]}], "omitted": n}`, at most 64 KB; the
   SDK theme's own names, Tailwind's palette and the SDK's `.oxy-…` rules are
   left out). A file over the claim's `limits.file_bytes`, one past
   `limits.files`, or one the platform would not take is **a warning in the
   detail, not a failed check**; its name is then `null` in its row.

**A production attempt** (`--environment production`) has one check,
**Production opens after promote** (`production_smoke`), which the platform
queues when a promote or a rollback moves production:

1. The claim names `"environment": "production"`. A deployment that answers a
   staging attempt instead is refused (exit `1`): it predates production
   checks.
2. **It waits until production serves the build**: the root page is re-read in
   a fresh browser context every 5 s, each signed read asking for an uncached
   copy, until `window.__OXY_APP__.buildId` is the attempt's build. A page of
   the build before, still cached somewhere, is never judged. Three minutes
   without it is `error`.
3. Every screen is opened as in step 5 above, and compared with the claim's
   `baseline` (what the build's **What changed** run saw on production before
   the move). It is `failed` when a screen has an error the baseline did not
   have for that screen and viewport, or was ready in the baseline and is not
   now. With no baseline (a promoting publish moves staging and production
   together, so **What changed** never ran; or a build was promoted before it
   did) nothing can be called new: production's errors are listed as warnings
   and the check is `skipped` (`3 errors on 2 of 14 screens, and no baseline
   from before the move to tell new ones apart`), so an error production
   already had neither tells anyone nor rolls production back. **The same
   holds screen by screen**: an error is called new only against the
   baseline's own entry for that screen and viewport. Where the baseline has
   none (its pass ran out of time before that screen, or production links to
   other screens now), what the screen shows is a warning (`… (not in the
   baseline: not called new)`), and a check with no new error but some of
   those is `skipped` (`2 errors on 1 of 14 screens the baseline from before
   the move cannot tell apart: not called new`), never `failed`. A baseline
   keeps at most ten errors a screen and viewport, so against an entry whose
   list is full an uncaught error it does not hold is not called new either
   (`… (the baseline's list of errors is full: not called new)`); a document
   that fails now, and a screen that was ready and is not, still are. A failed
   request or a refused one never fails it. The summary reads `14 screens, no
   new errors` or `2 new errors on 1 of 14 screens`, and `new_errors` lists
   each as `{path, viewport, error}`. No picture is taken and no file is kept.

On production **no environment header is sent** (production is what the URL
serves unnamed), and the requests that carry the credential are exactly the
ones a staging attempt signs. Every other rule below is the same on both.

**The page is opened as a reader.** The credential and `X-Oxy-App-Env: staging`
go only to reads under the app's base path, the ready beacon, and the app's own
data reads (`/api/projects/<its workspace>/query` and `/semantic-query`, which
also name the app). Any other read on the deployment's origin goes unsigned,
as an anonymous visitor's would. **A write the page attempts is never sent**:
a `/fn` call, a form post, an `/api` write. Each is recorded as a warning
(`write-refused`, `refused_writes` in the viewport's detail), and a page that
needed one to mount fails on the beacon, not silently. So a screen that loads
its data through a function shows that call refused: a warning, never a
failure by itself.

**The page reaches the deployment's own origin and nothing else.** It can read
the app's data as the checker, so it is given nowhere to send what it read: a
request to any other origin is never sent, whatever its method and whatever
it is for (a script, a font, an image, a `fetch`, a beacon, a frame, a popup,
a navigation), on staging and on production alike. Each is recorded as a
warning (`off-origin-refused`, `refused_off_origin` in the viewport's detail)
and never fails a check by itself. A loopback, private or internal-only
address is refused by a rule of its own. **So an app that loads a font, a
script or a tag from another host is checked without it.** A font falls back,
on staging and on production alike, so **What changed** compares the two
fallbacks. An app that cannot mount without a script from another host fails
**It loads** and **Every screen opens**, and the failure names what was not
sent (`…; not sent: GET https://cdn.example.com/lib.js (another origin)`):
serve it from the app's own bundle. A document redirected to another origin
(a sign-in on another host) is not followed, and is named as that.

Nothing a page showed reaches the job log or the runner's disk: no trace, no
response body, only statuses, URLs and the first line of an error. The
pictures and text of **What changed** are held in memory and sent to the
platform, where the app console shows them to people who may open that app's
staging.

**The page is a tenant's code, and the checker's token can read every org's
staging**, so five more things hold in this mode:

- **Chromium's sandbox is on.** Playwright starts Chromium without it unless
  told. A browser that cannot have one (on Linux it needs unprivileged user
  namespaces, and a user that is not root) makes each check that needs the
  browser an `error` that names the sandbox. It is never started without one.
- **The browser's environment holds no credential.** It is started with only
  what a browser needs (`PATH`, `HOME`, the temp directories, the display and
  locale variables, fonts and certificates, Playwright's own settings, a
  proxy's address without a password). `OXY_API_KEY`, `OXY_TOKEN`, whatever
  `--api-key-env` or `--token-env` named, and a CI's own tokens are not passed
  on.
- **A redirect never carries the credential, and its next hop is judged
  first.** Every request the check sends, signed or passed, is sent once, from
  outside the page, with redirects off, and its answer is handed to the
  browser whole. A `3xx` goes back as a `3xx`, and the browser follows it as
  its own request with none of the checker's headers. Before it is handed
  over, its next hop is held to the rules above: a hop to another origin or a
  private address, or one that would repeat a write (a `307` or `308` of a
  `POST`), is refused and recorded, and the page's request fails instead. So
  a sign-in redirect on the deployment is unsigned, and so is a hop that lands
  under the app's base again. The hops after that one are the browser's own:
  they are reads, and the browser can find no host for them but the
  deployment's (below).
- **No socket is opened.** A `WebSocket` a page or a frame constructs is
  handed to the check, which ends it (close code `1008`) before anything is
  sent, on the deployment's own origin too, and records it like any other
  refused request (`WS /api/live`, or `WS wss://… (another origin)`). That
  needs Playwright 1.48 or later; with an older one no page is opened, and
  each check that needs the browser is an `error` that says so.
  `WebSocketStream`, the other way to the same socket, is switched off in the
  browser. One socket is left: a worker's own `WebSocket` to the deployment's
  origin, which Playwright does not hand over. It reaches the platform as an
  anonymous visitor's would, and no other host.
- **The browser cannot find another host.** Not every way a page reaches the
  network is a request the check is shown: Chromium follows a redirect, opens
  a WebSocket from a worker or a WebTransport session, and acts on a
  speculation rule, a `preconnect` or a `dns-prefetch` without asking. Each
  needs an address, so Chromium is started with a resolver that answers only
  for the deployment's own host and port (`--host-resolver-rules`, and
  `--no-proxy-server` so that no proxy resolves in its place). An IP literal
  goes through the same resolver and fails the same way, as does the same
  host on another port. A peer connection (WebRTC) needs no name: its
  constructors are taken out of every frame before the page's code runs, and
  UDP that is not proxied is off
  (`--force-webrtc-ip-handling-policy=disable_non_proxied_udp`). The browser
  uses no system or environment proxy.

A check that throws here is written as `error` with why, so a row is never left
open by a crash. A request the platform could not take (the network, a 5xx, a
429) is sent again up to three times, 1 s, 2 s and 4 s apart (a file, once).

**How long it takes.** Each pass over the screens stops opening them after
2.5 minutes and says how far it got: a screen it never opened is not called
fine (`smoke` is then `error` unless a screen it did open failed). A staging
attempt's own waits end inside 9 minutes, a production attempt's inside 6.5.

Human mode prints one line per check to stderr as it lands; `--json` prints one
summary object to stdout (`checks[]` with each check's `kind`, `by`
(`platform` or `runner`), `status`, `summary` and, for a runner's check,
whether it was `reported`; then the platform's `state` and what is still
`open`). `--timeout`, `--app-env`, `--browser` and `--expect-selector` belong
to the other mode; the last three are refused with `--build`.

**Auth.** The platform's checker: its service token in `OXY_API_KEY`, sent as
`X-API-Key` when no bearer resolves (the workflow passes `--token-env` a
variable that is never set, so none does). Or a person who may open the app's
staging, on their own login. With an app id there is no lookup at all, which
is what lets the checker run it: that token may not list apps. `<org>/<app>`
is resolved by the app listing, so it needs a person. A sandbox agent token is
refused before any request. Playwright is resolved from the working directory,
as for `--browser`.

**Exit codes:** `0` every check has a verdict and none failed, or the attempt
was already closed; `9` (`CHECK_FAILED`) a check's verdict is `failed` or
`error`; `2` `--build` without `--report`, `--report`, `--attempt` or
`--environment` without `--build`, a bad `--attempt`, or an `--environment`
that is neither `staging` nor `production`; `4`, `5`, `6` a refused request (no or a
rejected credential, an unknown app, build or attempt, a malformed request);
`7` the platform was unreachable, a verdict could not be written after the
repeats, or the check functions had no verdict within 6 minutes. A verdict
that could not be written outranks `9`: the run broke, whatever the checks say.

### What the checks found on a build: `checks show`

```bash
oxyc checks show <org-slug>/<app-slug>           # the build staging serves
oxyc checks show acme/store --build 9087d7b      # a build by its build_id (or row id)
oxyc checks show acme/store --attempt 1          # an earlier attempt of the checks
oxyc checks show acme/store --wait --timeout 900 # poll until nothing is queued or running
oxyc checks show acme/store --environment production   # the check that followed a promote
```

Every build that reaches an app's staging is checked, and the results stay on
the build: **Builds and validates**, **Its checks pass** (the
`"check": true` functions), **It loads, desk and phone**, and **Follows the
design system** (the theme guard over the bundle's CSS, and the SDK version
`oxyc publish` recorded). A runner the platform starts drives them (`checks run
--build`, above). `checks show` reads them back from
`GET /api/customer-apps/{id}/builds/{build}/checks`; without `--build` the build
is the one staging serves (the `is_draft` row of `GET …/builds`). It prints who
ran the checks (with the link to the run when there is one), one line per
check, the findings under one that failed or could not run, and the result:

```text
acme/store · build 9087d7b · staging · attempt 2
  run by GitHub Actions run #1482 · https://github.com/…/actions/runs/123
  ✓ Builds and validates       bundle valid
  ✓ Its checks pass            3 of 3 passed
  ✓ It loads, desk and phone   desk 1.2s · phone 1.4s
  ✗ Follows the design system  src/index.css:68 restates --card
      src/index.css:68  restates --card, which theme.css defines; remove it
failed · 1 failed, 3 passed
```

`✓` passed, `✗` failed, `!` the check could not run (error), `-` skipped, `…`
queued or running. Where the app's org holds promotes on its checks, the list
also has **Every screen opens** and **What changed**, and rows a model wrote:

```text
  ✓ Every screen opens         14 screens, 0 errors
  ✓ What changed               4 of 28 screens differ · not seen by a person yet (advisory)
      note by a model (claude-…):
        Looks intended: /reorder.
        Look here first: /stores at phone.
  summary by a model (claude-…): Adds a reorder screen; the stores table moved a column.
```

**What changed** says how many screens differ from production and whether a
person has seen them (`seen by <who>` once someone marked them in the app
console). A **note** is a model's advice under a check, and the build's
summary is a model's too: each is marked as one, and neither is a verdict.
`checks show` does not say which checks hold a promote: that is the plan's to
say, `oxyc promote <app> --dry-run`.

**`--environment production`** reads the attempts that follow a promote
instead: one check, **Production opens after promote**, on the build
production serves (the `is_published` row of `GET …/builds`) unless `--build`
names one. The request adds `environment=production`.

When no runner picked an attempt up, or one stopped before it finished, the
platform closes its open checks as errors and `checks show` says so in one
line: `! the runner did not answer (…): run the checks again from the app's
Builds page`.
`--json` prints the server's body as it came, one object on stdout.
`--wait` re-reads the same build every few seconds while any check is queued or
running, up to `--timeout` seconds (default 600), and prints only the final
answer.

**Auth.** The checks are a staging build's evidence, so the server answers
only a caller who may open the app's staging (Oxy staff holding `develop_apps`
over its org): a person's login, or a token carrying that standing. A publish
token is answered not-found (exit 5), as when it reads back a run queued in
staging; a sandbox agent token is refused before any request.

**Exit codes:** `0` the checks passed, are still running, or none have run; `9`
(`CHECK_FAILED`) they failed; `7` with `--wait`, `--timeout` passed with checks
still running (they carry on server-side); `5` the app or build was not found,
or the environment serves no build; `2` a bad `--attempt`, `--timeout` or
`--environment`, or a slug where the credential needs a UUID; `4` no
credential, or the API rejected it.

## Sandboxes

```bash
oxyc env create <app> <name> [--from <env>] [--at <ts>] [--preset light|full] [--plane <key>=<mode> …] [--destination <db>=<mapped> …] [--fetch-host <host> …]
                                             # name is dev-<handle>, 1-12 chars a-z0-9-
oxyc env list <app>
oxyc env show <app> <name>
oxyc env update <app> <name> --plane <key>=<mode> … [--destination <db>=<mapped> …] [--clear-destination <db> …] [--fetch-host <host> …] [--replace]   # key=default clears a key
oxyc env reset <app> <name> --plane <key>[,<key>…] [--at <ts>]   # oltp, airhouse, storage, secrets, messages; --at: oltp branch, from production as of <ts>
oxyc env diff <app> <name> [--plane oltp] [--json]   # a branch sandbox's OLTP schema against production
oxyc env outbox <app> <name> [--limit <n>] [--json]    # email and notifications a `capture` environment kept
oxyc env delete <app> <name> [--yes] [--wait [seconds]]
oxyc env schedules <app> <name> [--on|--off] # staging's or a sandbox's switch; off by default

oxyc publish --app-env <name> [--env <e>]    # see "Custom apps" above
oxyc fn dev <function> [--input <json|@file|->] [--env-file <path>] [--watch] [--read-through [--env <e>]]   # local, in-process
oxyc fn call <app> <function> [--app-env <name>] [--data <json|@file|->]
oxyc fn run <app> <function> [--app-env <name>] [--as-schedule] [--data …] [--timeout <s>]
oxyc checks run <app> --app-env <name>       # see "Checks" above

oxyc invocations list <app> [--app-env] [--build] [--function] [--limit]
                                             # an invocation another app's call started (mode `call`)
                                             # prints `parent <id>`; --json carries `parent_invocation_id`
oxyc invocations held <app> <invocation-id>
oxyc logs <app> [--app-env] [--invocation] [--request] [--hours] [--limit]
oxyc logs <app> [--app-env <name>] --follow [--timeout <seconds>] [--json]

oxyc env secret list <app> --app-env <name>      # keys and flags, never a value
oxyc env secret set <app> <key> --app-env <name> (--value <text> | --value-env <VAR>)
oxyc env secret delete <app> <key> --app-env <name>
```

**`env create --from/--at/--preset/--plane`** branches a sandbox from production,
staging or another sandbox, optionally as of a past time, with each plane's
mode set (`--plane` repeats; it wins over `--preset`). With `--from`, the
sandbox starts on the parent's build and that build's migrations are queued for
it (a parent with no build gives a sandbox with none). You may fork only from an
environment you may open, so a sandbox agent token can fork only from a sandbox
it created, or from staging when it was minted with the staging option: `--from production`
(and `--from staging` without that option) is `400 invalid_parent` for it.
Plane keys and modes: `oltp` (`schema`, `branch`, `empty`), `airhouse`
(`write-only`, `branch`, `snapshot`), `storage` (`branch`, `empty`), `secrets` (`inherit`,
`empty`), `messages` (`invoker`, `capture`), `fetch` (`held-writes`, `allow`
with `--fetch-host`), `workspace-actions` (`held`, `refused`). `--preset full` is
`oltp=branch`, `secrets=empty`, `messages=capture` and `airhouse=branch`. **`env update`** reads
the environment's `planes_set`, merges the flags into it (`--plane a=default`
removes `a`) and PUTs the whole object; `--replace` sends exactly the flags.
Staging can be updated too; production has no planes (`409
production_has_no_planes`). **`--destination <db>=<mapped>`** makes this
environment write `<mapped>` instead of production's `<db>` over the build's
`nonProduction.destinations`, key by key; repeat it, and `env update` keeps the
ones it is not told about. **`--clear-destination <db>`** removes one (an empty
`--destination` value is a usage error). The mapped name is checked as at
publish (`400 invalid_planes`). **`--fetch-host <host>`** (repeatable) sets
the `fetch` plane to `allow` for exactly these registered provider sandboxes
(`{"mode": "allow", "hosts": [...]}`), so mutating `ctx.fetch` calls to them are
sent and listed as `(sent)` in `invocations held`; the list replaces the stored
one, a host that is not a registered sandbox is `400 invalid_planes`, and
`--plane fetch=default` turns it off. A bare `--plane fetch=allow` keeps the
stored list, and with none stored is a usage error. **`env reset`** puts the
named planes back to a clean copy of the parent's and prints each one's `done` /
`queued` (with its `run_id`): it empties `storage`, `secrets` and `messages`,
empties Airhouse's overlay, and re-cuts an `oltp=branch|empty` sandbox's own
OLTP branch from production as a queued run (`--at <ts>` cuts it as of that
time). On staging only `messages` resets (`409 plane_not_resettable` for the
others, which the team shares); a held lock is `409 environment_busy`. **`env
outbox`** lists what a `messages: capture` environment rendered and did not
send, newest first (`--limit`, default 50, at most 200; `--json` prints
`{messages, has_more}`; over MCP, `oxy_env_outbox`). A sandbox agent token sees
only messages captured since its sandbox began. A sandbox agent token may
update, reset or read the outbox of only a `dev-<handle>` sandbox it created.
`env show` prints the explicitly set planes as `set:`. **`env diff`** lists the
tables and columns a sandbox on its own OLTP branch (`oltp=branch|empty`) has
added (`+`), removed (`-`) or changed (`~`) against production's; a sandbox
without one has nothing to show, and a branch not yet cut or migrated is
`409 oltp_branch_unready` with the fix in its message.

Two plane modes name more than a keyword. **`--plane semantic=branch:<git branch>`**
pins the environment's semantic model to that branch of the app's workspace: the
server checks the branch exists (`400 invalid_planes` naming it otherwise),
compiles its head as a staging revision, and moves the pin when a later push to
the branch compiles. The environment answers `503 semantic_branch_not_ready`
until the first compile lands. `--plane semantic=default` (or `build-pin`)
returns to the build's own pin and clears the environment's. **`--plane
workspace-actions=preview`** runs an automation the app starts as a workspace
preview dry run on the environment's semantic pin (else production's revision) instead of holding or refusing it;
`--preset full` sets it.

`logs --follow` is the live tail: each line as a function prints it,
wherever the function runs, with no observability capture needed (the polled
`logs` reads ClickHouse and answers `501` without it). `--json` prints one
event per line — `open`, then `start` / `log` / `finish` per invocation,
`dropped` when lines were lost, and `done` last, on which it exits `0`. A
dropped connection is reopened with `Last-Event-ID`, and the server replays
the outcomes of what finished meanwhile, never the lines. Production without
`--app-env`; staging and sandboxes need staff with non-production reach.

A **sandbox** is a named, short-lived `dev-<handle>` environment of one custom
app: its own build pointer, storage silo, secrets, Airhouse sibling and — in
an org with an OLTP staging branch — its own copy of the app's database, with
reads hitting production and most writes either isolated or *held* (recorded,
not performed — see `invocations held`). It starts with no build, is deleted
explicitly or after 7 idle days, and an app has at most 20. Full contract,
including what is **not** isolated (`ctx.warehouse`) and the other gaps:
`internal-docs/custom-app-sandboxes.md`.

`ctx.oltp` in a sandbox runs in a schema of its own (`app_<app>__dev_<handle>`)
inside the org's staging branch. `publish --app-env` queues it: a copy of
staging's tables (rows up to a size cap), then the build's OLTP migrations.
`env show` reports it as `oltp_schema` — `status` is `seeding`, `ready`,
`failed` (with `error`) or `stale` (the branch was reset; publish again), and
`structure_only` lists the tables copied empty. Until it is `ready` a
`ctx.oltp` call in the sandbox is refused with a message that says which.

`env show` also prints one line with the environment's parent and each plane's
mode (`from staging · build=own semantic=build-pin … workspace-actions=refused`).
Those are today's behaviour for every environment, reported, not yet
configurable; `--json` carries them as `parent`, `fork_at`, `planes` and
`planes_error`.

The loop: `env create` → `publish --app-env` → `fn call` / `checks run
--app-env` → `invocations list` / `held` to read back what ran → iterate from
`publish` → `env delete --yes --wait` when done. `oxyc guide` has the same six
lines — between the two an agent adds to mint and revoke its own token — meant
to sit in an agent's context.

**`--app-env <environment>`** (`production`, `staging` or `dev-<handle>`,
validated client-side — exit `2` on a malformed name) is a *different axis*
from `--env`, which is the deployment: both can appear on the same command
(`oxyc fn call acme/store f --env dev --app-env dev-a1`). It is not a global
flag — only `publish`, `fn call`, `fn run`, `checks run`, `invocations list`
and `logs` take it. A publish-token credential is refused before any request for
`--app-env` other than `production` (exit `2`); `env`, `invocations` and
`logs` refuse one outright, for any environment, because sandbox management
is a staff console surface.

**An unattended agent drives this loop with a sandbox agent token**
(`oxy_sbx_…`), not a staff credential: `oxyc tokens create --sandbox-agent
--app <org>/<app>` mints one after a browser approval — see
[Authentication](#authentication) for what `oxyc` then refuses, and
`internal-docs/custom-app-sandboxes.md` §2 for the agent's procedure. With
it, `--app-env dev-<handle>` is required on every verb above that takes one.

**`env secret`** reads and writes one sandbox's own secrets, for any
credential that reaches the sandbox, and only a `dev-<handle>` environment —
never staging's or production's. `list` prints each key with `is_set`,
`required` and `inherits_staging`; no verb returns a value. `set` takes the
value from `--value`, or from an environment variable with `--value-env` so it
stays off the command line. A sandbox with no value of its own reads
staging's.

**`env delete`** without `--yes` asks on a terminal and exits `8` (refused)
off one, same as `oltp reset`. `--wait [seconds]` (default 120) polls until
the teardown finishes and prints `{"name","status":"deleted"}`; past the
deadline it exits `7` (retryable) rather than hanging.

**`fn call`** POSTs directly to `{target}/customer-apps/{org}/{app}/fn/{name}`
(no `/api`) — the response is Server-Sent Events, not JSON, so `oxyc` parses
the `log` / `data` / `done` / `error` frames itself. It exits `0` only when
the stream ends `done` with a 2xx status; a function that threw, or answered a
non-2xx, is a function-level failure (exit `1`, `ok: false` in the JSON), kept
distinct from a non-2xx on the POST itself (exit per the usual status mapping
— e.g. `EnvironmentHasNoBuild` before the stream starts). The
`x-oxy-invocation-id` response header becomes `invocationId` in the result.

**`fn dev`** runs a handler locally, from the app directory, with no server and
no credentials: it bundles `functions/<name>.ts` with the esbuild call `oxyc
publish` uses, runs it in-process on `createTestContext` from
`@oxy-hq/sdk/testing`, and prints the response and every host op the handler
made (`host ops: email.send`, one line per call). The context is seeded from
`oxy-app.json` — the function's capabilities and destinations — and `ctx.env`
from `--env-file` (default `.env`; never your shell). `--input` is the request
body, as `fn call --data`. `--watch` re-runs on a change under the app
directory. It exits `0` for a 2xx `Response`, `1` when the handler throws or
answers non-2xx, `2` for a function the manifest does not declare. **A local run
is not the isolate:** no timeout, memory or log limits, Node globals the isolate
lacks, and every warehouse, semantic, storage, fetch and email call is stubbed
in memory — nothing reaches a deployment. Check it where it really runs with
`fn call` against a sandbox.

`fn dev --read-through [--env <name|url>]` sends exactly `ctx.query`,
`ctx.warehouse.query` and `ctx.semantic.query` to that deployment, through
`POST /api/projects/{project}/query` and `/semantic-query` (the routes a
published app calls), authenticated as `oxyc api` is (`OXY_TOKEN` or your
`oxyc login`). The server decides what you may read. The project is `--project`
/ `OXY_PROJECT`, else looked up from `oxy-app.json` `slug` + `orgSlug`. Every
other call — writes, transactions, storage, fetch, email — stays stubbed, the
report marks each call `real` or `stubbed`, and a local run is still not the
isolate.

**`env schedules`** reads, or with `--on` / `--off` flips, the schedules
switch of staging or a sandbox (`GET`/`PUT
/api/customer-apps/{id}/environments/{name}/schedules`). Off by default: a
schedule outside production reads production data on a timer and calls third
parties with staging's credentials, so an environment fires its functions'
`schedule`s only once staff turn it on. On, it has one schedule row per
function its build schedules, kept in step by every publish to it; `--off`
removes them. Production has no switch (exit `2`) — its schedules always run.
Staff only: a sandbox agent token is refused before any request (exit `2`).
A scheduled fire, and a delivery to the environment's own webhook route
(`/api/webhooks/apps-env/{environment}/{org}/{app}/{function}`, verified with
that environment's own secret), are not a sandbox's activity.

**`fn run`** queues a function as a background run — the console's **Run
now** — and polls it to a verdict (`--timeout`, default 300 s), unlike `fn
call`, which is the function's own route. It runs as the system (the org
owner, no caller), with the function's retry policy; outside production only a
`"check": true` function runs. **`--as-schedule`** runs a function that
declares a `schedule` once, as its cron would: no input (`--data` is exit
`2`), the environment's build and policy, whether or not its switch is on —
the way to test a scheduled function in a sandbox without turning schedules
on. A function with no schedule is `409 not_scheduled` (exit `6`), production
included. `--json` prints `{function, environment, runId, status, ok, trigger,
answer, error?, invocationId}`; exit `1` when the run did not end `done`.

**`invocations held`** is what the non-production write policy did *not* do —
production's would-be effect, recorded rather than performed. It is `[]` for a
production invocation, since nothing is held there.

## Mail

A function whose `oxy-app.json` entry declares `mail` runs when a message
arrives at the app's address (`<org>--<app>@<mail domain>`; `staging--…` and
`<dev-handle>--…` for the other environments). `oxyc mail` shows the address,
tests the function with a raw message, and works the messages held back.

```bash
oxyc mail address <org>/<app> [--app-env <name>] [--json]    # where mail goes; none without a mail domain
oxyc mail deliver <org>/<app> --file <message.eml> --app-env <name> [--json]   # a test delivery
oxyc mail held <org>/<app> [--app-env <name>] [--json]       # held messages, newest first, with why
oxyc mail release <org>/<app> <id> [--app-env <name>] [--json]   # deliver one as it would have been
oxyc mail discard <org>/<app> <id> --yes [--app-env <name>]  # delete one for good
```

All take `--app-env` (production when left out), `--env` and `--token-env` as
`fn run` does, and a sandbox agent token reaches only its own sandbox.
**`deliver`** sends the file's raw bytes as `message/rfc822`, at most 30 MiB,
and runs the whole pipeline with every receiver verdict `not_checked` and
`test: true` on what the function sees. The sender policy still applies: a From
address that is neither an org member nor in `allowFrom` is held, which is how a
hold is tried out. `deliver` is refused for production, before any request:
production mail comes from a real address. `release` applies the pauses and needs
the function to still exist, but not the sender policy, with one exception: a message held
for `paused` has not met the policy yet, so its first `release` runs it and may answer `held`
again with the policy's reason (`sender_not_allowed`, `dmarc`, `spam`; exit 0), after which a
second `release` delivers it. Both print
`delivered, run <id>` or `<outcome>: <reason>`. `--json` prints the server's
answer, `{id, outcome, reason?, run_id?}` with snake_case names; `held` lists
`id`, `from`, `from_name`, `subject`, `received_at`, `reason`, `to`, `verdicts`,
`test`, `size` and `attachment_count`. `discard` needs `--yes`.

A held message's `reason` is `spam`, `dmarc`, `sender_not_allowed`, `storage_full` or
`paused`. `paused` is what mail from outside gets while the app or the function is paused:
it is held rather than refused, so nothing is lost, and `release` delivers it once the
pause ends (a test delivery to a paused app answers `paused` instead and stores nothing).
An app environment holds at most 500 messages: the next is dropped with outcome `dropped`
and reason `held_full`. Held mail older than 30 days is deleted. Discard or release
messages to make room.

| Exit | When |
| --- | --- |
| `0` | outcome `delivered` or `held` |
| `1` | outcome `dropped` (reason `virus`, or `held_full`), or any other failure |
| `2` | a usage error: production for `deliver`, a missing or oversized `--file`, `discard` without `--yes`, a sandbox token outside its own sandbox |
| `5` | outcome `no_such_address`, or a `404` (unknown app, or an id that is not held) |
| `6` | outcome `unreadable`, or another refused request (`409 production_refused` from the server) |
| `7` | outcome `paused` (retry later), or a server error |

## Workspace previews

```bash
oxyc preview create <branch> [--wait [seconds]] [--json]
oxyc preview list [--json]
oxyc preview show <branch> [--json]
oxyc preview delete <branch> [--yes] [--json]
oxyc preview checks <branch> [--json]

oxyc preview run <branch> <kind> <ref> [--variables <json|@file|->] [--read-live-only]
                  [--window-from <iso>] [--window-to <iso>] [--resource <name>...]
                  [--wait [seconds]] [--json]
oxyc preview runs list <branch> [--json]
oxyc preview runs show <run-id> [--wait [seconds]] [--json]
```

A **preview** opens a workspace branch on the real product, against real data,
without the branch being live — staff only. `create` compiles the branch's
head into a staging revision (or reuses a ready one for that commit) and is
idempotent; `--wait [seconds]` (default 120) blocks until the compile is
`ready` or `failed` instead of returning the `compiling` item the request
itself answers with, and exits `7` (retryable) past the deadline. There is no
single-preview route: `show` fetches `list` and filters it client-side, so its
`5` (not found) is synthesized here, not a literal 404.

The loop: `preview create --wait` → `preview checks` → `preview run` →
`preview runs show --wait` → iterate → `preview delete --yes` when done.

**`<kind>`** is `procedure` or `airway_sample` — the only two `POST
/previews/runs` accepts (exit `2` client-side on anything else, naming the
read-back verb). `transform_build` and `compare` runs are queued by the
server's own Airway change check, never started here; `preview runs list`
surfaces them alongside the kinds you *can* start, and `preview runs show
<run-id> --wait` reads any of the four back — a procedure's held steps, a
transform build's or compare's outcome, or a sample's ask and result.
`--variables` / `--read-live-only` are `procedure`-only; `--window-from` /
`--window-to` / `--resource` (repeatable) are `airway_sample`-only.

Every verb needs `{workspace}` resolved — `--workspace <id>`, exactly the way
`oxyc api {workspace}/...` resolves it; there is no second workspace
resolver. A deployment with `OXY_PREVIEW_RUNS` off answers every runs route
`404 preview_runs_disabled`, surfaced the same way any other server refusal
is: the server's own `code` rides along on the thrown error, and the exit
class follows the usual HTTP-status mapping (`400`/`409` → `6`, `404` → `5`).
Full contract: `internal-docs/workspace-previews.md`.

## The CI compile gate

```bash
oxyc compile <branch> --workspace <id> [--wait] [--timeout <s>] [--json]
```

Asks the deployment to compile `<branch>` of the workspace — the commit GitHub
has for it, as the workspace's registered subdirectory — into a **staging**
revision, which is never promoted, and with `--wait` polls until it is `ready`
or `failed`. It is the customer repo's `validate.yaml` gate, and replaced the
`oxy compile --skip-migrations --json` that job ran against a throwaway
Postgres; `oxy compile` itself stays, for a local database.

`--json` prints `{status, workspace_id, branch, git_sha, revision_id,
file_count_seen, file_count_compiled, file_count_failed, failures, error}`;
`failures` is always an array of `{path, kind, message}`, the shape
`oxy compile --json` printed (pinned in `compile.test.ts`). Exit `0` compiled
(or, without `--wait`, queued), `9` compiled and recorded file failures, `1`
failed with no file failure (the compile did not run to the end; re-run), `4`
not signed in or not allowed, `5` no such workspace or a branch GitHub does not
have, `7` `--wait` ran out.

Who may: a person with Factory access and editor standing in the workspace, or
— in GitHub Actions, through trusted access (`OXY_SERVICE_ACCOUNT`,
`id-token: write`) — the org's service account whose trust policy grants it a
workspace grant (`viewer` is enough; it adds this and nothing else). The
template's README ("What CI checks") has the setup.

## Development commands

```bash
oxyc validate [-f <file>] [--json]
oxyc migrate-automations [path] [--dry-run]
oxyc mcp
oxyc guide
oxyc skills install | list
oxyc cache clear
oxyc exit-codes
```

**`validate`** checks workspace YAML against `json-schemas/*.json`, which are
generated from the Rust config types, and then as the runtime checks each file
once it has loaded. No network, no token. It replaced `oxy validate`, whose
one-release stub was deleted 2026-11-26.

| File | Schema |
| --- | --- |
| `config.yml` / `config.yaml` at a workspace root | `config.json` |
| `*.automation.yml`, `*.procedure.yml` (`*.workflow.yml` is not a recognised kind; `oxyc migrate-automations` renames it) | `workflow.json` |
| `*.agentic.yml` | `agentic.json` |
| `*.agent.test.yml` | `agent-test.json` |
| `*.view.yml`, `*.topic.yml`, anywhere the compiler finds them (`.yml` only) | `view.json`, `topic.json` |

Past the schema:

- **References**, against the `config.yml` of the workspace each file is in (the
  outermost one the walk finds above it; with `--file`, the nearest one above
  the directory you run in, as `oxy` read it).
  An automation's `execute_sql` `database:` and `omni_query` / `looker_query`
  `integration:` must name an entry of that kind, including inside a
  `loop_sequential`. An agentic agent's `databases:` and `llm.ref` must name a
  database and a model; the Rust command never checked those.
- **Rules** the runtime applies to an automation: a non-empty `tasks:` and task
  `name:`, an `export:` format the task kind supports, `http_request`
  `timeout_secs` from 1 to 120, `dry_run_limit` at least 1, and a
  `consistency_prompt` that parses as a template (a structural check of the
  template, not minijinja's full grammar).
- **Views and topics**: no `inherits_from:` or `{{ globals.* }}` (removed), and
  every `{{variables...}}` well formed.

A `config.yml` nested inside a workspace (an Airform project's, say) is not
checked as a workspace config. Workspace files with no `config.yml` above them
are one `missing` finding. Each finding in `--json` has a `kind`: `parse` (the
file does not load), `ref`, `rule` or `missing`. Where a generated schema is
stricter or looser than the runtime's deserializer (an alias, `serde(other)`, a
`deny_unknown_fields` `schemars` cannot see), `src/validate/serde-leniency.ts`
patches it, and `fixtures/validate-parity/` pins every verdict against the one
`oxy validate` gave.

**Exit codes:** `0` clean; `9` (`CHECK_FAILED`) at least one finding — `oxy
validate` exited `1`, so a script testing `$? -eq 1` changes; `1` nothing could
be read; `2` a kind `--file` cannot check; `5` a `--file` path that does not
exist.

Every **`oxy-app.json`** it finds is checked for data placement — the shape of
the data picks the store: facts and history in Airhouse (`ctx.airhouse`),
records in OLTP (`ctx.oltp`), files in `ctx.storage`, customer warehouses
read-only. These fail the run:

- `customerWarehouseWrites` that is not `{ "<database>": "<reason>" }`, or names
  a database missing from the function's `destinations`;
- `"airhouse": { "enabled": true }` in an app whose slug cannot derive a writer
  (`-` → `_`, 1–56 of `[a-z0-9_]`, starting with a letter; no `_` in the slug);
- `airhouseMigrations` without a `dir`, with one that does not exist, or with
  `migrations.dir`'s; and in its `*.sql`, `PRIMARY KEY`, `UNIQUE`,
  `CREATE INDEX`, `REFERENCES` or `FOREIGN KEY` (DuckLake has none), or a
  `CREATE`/`ALTER`/`DROP`/`INSERT`/`UPDATE`/`DELETE`/`COMMENT ON` target not
  written as `app_<writer>.<name>`.

Warnings print on stderr and do not fail: each customer-warehouse exception,
`CREATE SCHEMA` in a migration, and `ctx.secrets.set` holding state (a
`JSON.stringify` value, or a state-like key that is not a credential's). The SQL
checks are lexical; the server's parser is the authority.

Each declared **Oxy Function** is then linted — its entry and every relative
import it reaches, comments and strings masked — for the mistakes that work
locally and fail closed in production. These fail the run, each naming the
file, the line, the call and the fix:

- `capability` — a `ctx.<area>.<op>` call whose manifest capability the function
  does not declare: `ctx.secrets.set` → `secrets.write`, `ctx.email.send` →
  `email.send`, `ctx.org.*` → `org.read`, `ctx.storage.*` → `storage.read` /
  `storage.write` (`copy` needs both), `ctx.oltp.*` → `oltp.enabled`,
  `ctx.airhouse.*` → `airhouse.enabled`. The map is
  `src/publish/capabilities.ts`, held to the host's `FunctionCapabilities` by a
  Rust test.
- `isolate-global` — a value use of `Buffer`, `TextEncoder`, `TextDecoder`,
  `Blob`, `File`, `FormData`, `crypto.subtle` or `process.*`: the isolate is bare
  `deno_core` and each is a `ReferenceError` at runtime. A name the file declares
  itself (`const Buffer = …`, `import { TextEncoder } from "./polyfill"`) is not
  one; nor is a `typeof` guard or a type annotation.
- `destinations` — a `ctx.warehouse.insert` / `exec` / `upsert` or `ctx.tx` in a
  function with no `destinations`, or naming a database not in them.

The engine half — `upsert` off Postgres / DuckDB, `ctx.tx` off Postgres, a
customer-warehouse write with no `customerWarehouseWrites` reason, a write to
the org's OLTP store — needs the database list, which only the server has;
`validate` says so and `oxyc publish` runs it before the upload.

**`proxy`** forwards a local dev server's Oxy calls to a cloud target with your
login token attached. Defaults: side-effecting calls are **held**, tracking
events are **dropped**, auth endpoints reach the backend unauthenticated so
sign-in works, and the cached token never overrides a real browser session. A
production target (any host under `oxygen-hq.com`) is refused without `--yes`.
Each Oxy Function call carries a W3C trace — the SDK's, or one minted here — and
prints `↳ <status> fn <name>  request_id=…  trace_id=…`.

`--app <org>/<app> --app-env <name>` also opens the app's own page in a
non-production environment. Requests under `/customer-apps/<org>/<app>/` — the
document, its assets, the beacon and `/fn` calls — are sent with
`X-Oxy-App-Env: <name>` and **without the browser's cookie, `Origin` or
`Referer`** (the server answers `400` to an environment beside a cookie, and
its origin gate would refuse a loopback page at a cloud host; the token is the
credential). Because the browser's origin no longer reaches the server, the
proxy asks the origin gate's question itself: a request under the base must
arrive at a loopback `Host`, and an `Origin` or `Referer` it sends must be a
loopback page, and a browser request marked `Sec-Fetch-Site: cross-site` never passes, or it is refused `403 origin_not_local` before the token is
added — another site open in the same browser cannot act with it. Every
other path is forwarded as before. On start the proxy prints
`open http://127.0.0.1:<port>/customer-apps/<org>/<app>/ — dev-x of <org>/<app> on <target>`.
The name is `staging` or a `dev-<handle>` sandbox; `--app-env` alone is exit `2`,
and so is `--app-env production` (reads already hit production — leave it out).
In a **`dev-<handle>` sandbox** the app's own side-effecting calls are forwarded
without `--allow-writes`, since a sandbox's writes land in its own homes or are
held server-side; the hold applies to everything else, and to staging, as
before. Events are still dropped. For the same reason a sandbox proxy needs no
`--yes` against the product host; staging, or a sandbox with `--allow-writes`,
still does.

A **sandbox agent token** must pass `--app <org>/<app> --app-env dev-<handle>`
(exit `2` otherwise): everything else it could proxy, the server refuses.

```bash
oxyc proxy --app acme/store --app-env dev-a1    # then open the printed URL
```

**`migrate-automations`** renames every `*.procedure.yml` / `*.workflow.yml`
under `path` (default `.`) to `*.automation.yml`, then rewrites references to
the old extensions — `src:`, `workflow_ref:`, glob includes — in every `.yml` /
`.yaml` / `.sql` file. Local only: no network, no token. `--dry-run` prints the
rename plan and writes nothing. It replaced the Rust `oxy migrate-automations`,
whose one-release stub was deleted 2026-11-26.

- **It never overwrites.** A file whose `.automation.yml` target already exists,
  or two files that map to one name (`x.procedure.yml` beside `x.workflow.yml`),
  is a collision: listed on stderr, skipped, and left for you. Collisions alone
  still exit `0`.
- **The rewrite is a plain substring replace**, so a reference to a collided
  file is rewritten too, and points at a name that exists only once you resolve
  the collision. References are rewritten only on a run that renamed something.
- It skips `.git`, `.worktrees`, `.oxy_state`, `target`, `node_modules`, `dist`,
  `build`, `.venv` and every other dot-directory, and leaves a file that is not
  UTF-8 alone. Only the `.yml` spellings are renamed.
- A path that does not exist exits `5`; a path that is a file exits `2`.

**`mcp`** serves the API over stdio as four generic tools — `oxy_routes`,
`oxy_schema`, `oxy_request`, `oxy_whoami` — rather than one per endpoint, so
those schemas cost ~2 KB per turn and reach endpoints added after this
package shipped. Two named exceptions trade that minimalism for validation an
agent needs to drive a loop unsupervised: the **sandbox loop**
(`oxy_env_create`/`list`/`show`/`update`/`reset`/`outbox`/`delete`, `oxy_publish_sandbox`,
`oxy_fn_call`, `oxy_checks_run`, `oxy_invocations_list`/`held`, `oxy_logs`)
and **workspace previews** (`oxy_preview_create`/`list`/`show`/`delete`/
`checks`/`run`/`runs_list`/`run_show`). Each tool calls its CLI verb's own
request-building function, so a tool's result is the same JSON document that
verb's `--json` prints, and a failure carries the server's own error code
plus the exit-code class (`[exit 5 NOT_FOUND]`) the way `oxyc`'s exit code
would. `oxy_env_delete` / `oxy_preview_delete` need `confirm: true` (there is
no terminal to ask on inside an MCP server), and `oxy_publish_sandbox`
requires a `dev-<handle>` `appEnv` and refuses production, staging or a
promote client-side — it can never reach the live channel.

**Its credential is the token variable and nothing else.** An agent runtime
starts `oxyc mcp` with the agent's own token in `OXY_TOKEN` (or the
`--token-env` variable); with the variable unset the server exits `4` before
serving a tool, rather than running on the `oxyc login` of whoever owns the
machine. To serve on your own login, start it with `--login`.

```bash
# an agent, on its own token
claude mcp add oxyc -e OXY_TOKEN=oxy_sbx_… -- npx -y @oxy-hq/cli mcp --env dev
# you, on your login
claude mcp add oxyc -- npx -y @oxy-hq/cli mcp --login --env production
```

**A sandbox agent token (`oxy_sbx_…`) is served a different, smaller list**:
the fourteen sandbox-loop tools, `oxy_whoami` (the token's `kind`, `expires_at`,
`apps` and `minter`), and four that exist only for it — `oxy_env_secret_list`,
`oxy_env_secret_set` and `oxy_env_secret_delete`, which accept only a
`dev-<handle>` `appEnv`, and `oxy_token_revoke`, which needs `confirm: true`.
`oxy_request`, `oxy_routes`, `oxy_schema` and the preview tools are dropped,
and refused if called by name: the server answers that token `404` on all of
them, and a tool that can only fail still costs its schema every turn. A dead
token ends the server at startup with exit `4`.

**`guide`** prints a page to paste into `AGENTS.md` / `CLAUDE.md`.
**`skills install`** symlinks the bundled Oxy platform skills into
`~/.claude/skills`; it refuses to run from an `npx` cache, whose symlinks dangle
once npm reclaims it. The same skills are published to
[`oxy-hq/skills`](https://github.com/oxy-hq/skills) for every other agent —
`npx skills add oxy-hq/skills`, or the Claude Code plugin `oxy@oxy-hq`. They are
written in `skills/` here; see `internal-docs/platform-skills.md`.

## Exit codes

```
0  success
1  failure with nothing more specific to say
2  usage error — a bad flag, a missing argument, a malformed value
4  not authenticated, or the token was rejected (401/403)
5  not found (404), or an unknown customer
6  the request was malformed (4xx other than 401/403/404)
7  unavailable — 5xx, a timeout, or the network failed. Retryable.
8  refused — the operation would have destroyed or overwritten something
9  a check ran and the answer was no (`oxyc checks run`, `oxyc checks show`, `oxyc bootstrap verify`, `oxyc looker test`, `oxyc evals run --min-accuracy`, `oxyc validate`, `oxyc model check`, `oxyc demo --shots` and `--press`, `oxyc compare` when a screen does not open; `oxyc promote` when production moved and its check after the promote failed)
```

`4` almost always means the wrong `--env`. A person logs in again. An agent on
its own token (`tokens create --agent` or `--sandbox-agent`) does not: there,
`4` means the token expired or was revoked, and the agent stops and reports.
`7` is worth retrying; `6` never is.

## Environment variables

| Variable | Default | Meaning |
| --- | --- | --- |
| `OXY_TOKEN` | — | any credential, sent as a bearer; overrides the login cache and GitHub OIDC. `from-proxy`: an egress proxy adds it, so none is sent ([A token the proxy adds](#a-token-the-proxy-adds)) |
| `OXY_API_KEY` | — | an API token, for the `/external/api` surface and for `checks run`; with `checks run --build`, the platform checker's service token (the name is historical: it held a legacy API key until those were removed) |
| `OXY_SERVICE_ACCOUNT` | — | the **ID** of the service account a trusted-access exchange acts as (`--service-account`); never `<org>/<name>` |
| `OXY_OIDC_TOKEN_FILE` | — | a file holding a token from an OIDC issuer the org registered, traded at the exchange instead of GitHub's ([A service on another platform without a stored secret](#a-service-on-another-platform-without-a-stored-secret)) |
| `OXY_AGENT` | detected | the name of the agent driving `oxyc`, sent in the user agent — see below |
| `OXY_CREDENTIALS_PATH` | OS config dir | the shared `credentials.json` |
| `OXYC_ORG` | `oxy-hq` | GitHub org the customer repos live in |
| `OXYC_CUSTOMER_TOPIC` | `oxy-customer` | topic that registers a customer repo |
| `OXYC_DOSSIER_ROOT` | `~/.oxyc/dossiers` | where customer clones go |
| `OXYC_REPO_ROOTS` | scanned | where to look for our own checkouts |
| `OXYC_TEMPLATE_DIR` | shipped `template/` | use a working copy instead |
| `OXYC_SCHEMAS_DIR` | shipped `json-schemas/` | use a working copy instead |
| `OXYC_SKILLS_DIR` | shipped `skills/` | use a working copy instead |
| `OXYC_SKILLS_TARGET` | `~/.claude/skills` | where `skills install` links |
| `OXYC_CACHE_DIR` | `<cache>/oxyc` | cache root |
| `OXYC_CACHE_TTL` | `3600` | seconds the customer listing is cached |
| `OXYC_LIST_LIMIT` | `1000` | max repos listed from GitHub |
| `OXYC_SEARCH_LIMIT` | `1000` | max pull requests searched by `activity` |
| `OXYC_DIFF_LINES` | — | cap on diff lines printed by `update` |
| `OXYC_DEBUG` | — | `1` keeps the stack on an unexpected throw |
| `OXYC_QUIET` | — | `1` is `--quiet` |
| `OXYC_YES` | — | `1` is `--yes` on every command: no confirmation is asked for ([Confirmations](#confirmations-never-wait-on-an-agent)) |
| `OXYC_NO_PROMPT` | — | `1` never prompts even at a terminal: an unconfirmed command exits `8` instead |
| `OXYC_POLL_MS` | `3000` | how often `experiments price --wait` polls |
| `OXYC_DRY_RUN` | — | `1` makes `launch` print the command instead of running it |
| `NO_COLOR` / `FORCE_COLOR` | — | force plain / coloured output |
| `HTTPS_PROXY` / `HTTP_PROXY` | — | requests go through it. On Node 22.21+ and 24.5+, `oxyc` turns on Node's proxy support itself (`NODE_USE_ENV_PROXY`), re-running once if it has to. Older Node cannot proxy `fetch`, and the error says so |

**In a Claude Code cloud session,** the repo's SessionStart hook installs
`oxyc` and keeps an agent token across shell calls. The environment must allow
the Oxy hosts, or hold a network secret for them with `OXY_TOKEN=from-proxy`. Setup: the `oxy-custom-apps` skill, "Headless and cloud
sessions".

**An agent should set `OXY_AGENT`.** Every request `oxyc` makes to a deployment
carries the user agent `oxyc/<version>`, with `agent/<label>` after it when an
agent is driving, and `mcp` last when the call came through `oxyc mcp` —
`oxyc/0.6.0 agent/release-bot mcp`. The server records it on audit rows and in
each token's usage, and it is the one thing there that tells an agent from the
engineer running the same commands. The label is `OXY_AGENT`, held to
lowercase letters, digits, `.`, `_` and `-` and to 32 characters (anything else
becomes `-`). With `OXY_AGENT` unset, Claude Code is recognised by the
`CLAUDECODE` variable it exports and labelled `claude-code`. It identifies
honest callers in a log; it is not a credential and grants nothing.

## Output contract

**stdout carries the response body and nothing else.** Progress, warnings,
errors and hints go to stderr, and a failure never exits `0`.

Attached to a TTY you get colour, aligned tables and a searchable picker.
Piped, you get markdown tables and no colour. Raw `api` response bodies are
byte-identical in both, so `| jq` always works.

## Development

```bash
pnpm install
pnpm build          # tsdown; `prebuild` runs codegen
pnpm test           # vitest; `pretest` builds
pnpm typecheck
pnpm lint           # biome
pnpm build:binary   # standalone executables (needs bun)
```

The package ships four directories — `dist`, `json-schemas`, `skills`,
`template` — and the last three are resolved at runtime relative to
`package.json`. `scripts/ci/verify-cli-package.mjs` checks the packed tarball
on every PR.

Maintainer's notes — release process, catalog generation, OpenAPI curation, CI
gates: [`internal-docs/oxy-api-cli.md`](../../internal-docs/oxy-api-cli.md).

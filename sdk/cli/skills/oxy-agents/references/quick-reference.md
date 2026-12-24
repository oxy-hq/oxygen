# `.agentic.yml` quick reference

Dense tables. The reasoning behind them is in [../SKILL.md](../SKILL.md); a
starter file is [../templates/agentic-template.yml](../templates/agentic-template.yml).

## File

| Rule | Detail |
| --- | --- |
| Name | `<name>.agentic.yml`. `.agentic.yaml` is not deployed to the cloud |
| Location | anywhere in the workspace, except under a dot-directory, `build/`, `dist/`, `target/` or `node_modules/` |
| Not deployed | any file with `.test.` in its name (that is the eval-file convention) |
| Referenced as | its workspace-relative path, e.g. `agents/sales.agentic.yml`. The UI shows the stem (`sales`) |
| Unknown keys | ignored silently at every level, by the runtime and by both validators |
| Duplicate keys | a YAML parse error |
| Ignored keys | `runtime: fsm`, `validation`, `semantic_engine`, `states:` (except `solving.model` / `.thinking`), automations in `context:`, and `llm.max_tokens` / `llm.advisor` off Anthropic. The run goes on and records them as `ignored_keys` |
| Editor schema | `# yaml-language-server: $schema=https://raw.githubusercontent.com/oxy-hq/oxygen/refs/heads/main/json-schemas/agentic.json` |

## Top-level fields

| Field | Type | Default | Notes |
| --- | --- | --- | --- |
| `instructions` | string | none | The system prompt, and the only place for guidance |
| `timezone` | IANA name | config.yml `timezone:`, then UTC | Used for "today" and relative dates. An invalid name fails the run |
| `databases` | list of config.yml database names | `[]` | Combined with the databases the context references. There is no all-databases fallback |
| `context` | list of globs | `[]` | Relative to the workspace root, wherever the agent file sits |
| `llm` | map | see below | Model, key, thinking |
| `thinking` | thinking form | none | Unset, the model thinks adaptively. `llm.thinking` overrides it |

An instruction-only agent (`instructions`, and no `databases`, `context` or
`states`) is one LLM call. It runs no tools and no queries.

## `llm:`

| Field | Default | Notes |
| --- | --- | --- |
| `ref` | none | A `name:` under config.yml `models:`. Supplies the vendor, key (a workspace secret in the cloud), base URL, Azure settings and headers |
| `model` | from `ref`, else the first config.yml model | A provider model ID. Setting `model` without `ref` skips config.yml entirely, so the key must come from `api_key` or the server environment |
| `vendor` | from `ref`, else `anthropic` | `anthropic`, `open_ai` (Responses API) or `open_ai_compat` (`/chat/completions`). The runtime also accepts `openai` and `openai_compat`, and so does `oxyc validate` |
| `api_key` | from `ref`, else `ANTHROPIC_API_KEY` / `OPENAI_API_KEY` on the server | Prefer `ref` |
| `base_url` | from `ref`, else the provider default | `open_ai_compat` defaults to `http://localhost:11434/v1` |
| `max_tokens` | 4,096 without thinking; 16,384 (or budget + 4,096) with thinking | A value you set is used as-is, and thinking tokens count against it. Applies on Anthropic only |
| `thinking` | none | Beats top-level `thinking` |
| `extended_thinking` | none | `{model, thinking}`. Replaces both while the user's extended-thinking toggle is on |

A `ref` that is not in config.yml is not an error at load time. The agent falls
back to a built-in Claude model and the server's `ANTHROPIC_API_KEY`.
Google/Gemini models are not supported in agents.

## Thinking

| Form | Meaning |
| --- | --- |
| `adaptive` | the model decides |
| `disabled` / `"disabled"` | off |
| `effort:<level>` / `{effort: <level>}` | `low`, `medium`, `high`, `xhigh`, `max`. An unknown level means `medium` |
| `{budget_tokens: N}` | hard ceiling. Native on Claude 3.7 to 4.6 |
| any other string | silently **disabled** |
| `false` / `true` | parse error |

Precedence, highest first: the extended-thinking toggle, then `states.solving.thinking`
(older files), then `llm.thinking`, then top-level `thinking`, then adaptive.

| Provider | `adaptive` | `effort` | `budget_tokens` |
| --- | --- | --- | --- |
| Anthropic, Claude 4.7+ | native | native, all 5 levels | API rejects it; Oxy sends the nearest effort level and warns |
| Anthropic, Claude 4.6 | native | native; `xhigh` → `high` | native |
| Anthropic, 3.7 to 4.5 | sent as a mid-range budget | sent as a budget; `xhigh` → `high` | native |
| OpenAI (`open_ai`) | the model's default reasoning | reasoning effort; `xhigh` and `max` → `high` | ignored |
| `open_ai_compat` | chain-of-thought prompt | chain-of-thought prompt | chain-of-thought prompt |

## `context:` buckets

| Matches | Becomes | Also |
| --- | --- | --- |
| `*.view.yml`, `*.view.yaml` | semantic catalog | its `datasource` / `data_source` adds a database |
| `*.topic.yml`, `*.topic.yaml` | semantic catalog | |
| `*.sql` with an `oxy:` header | verified query, run verbatim when chosen | header `database:` adds a database |
| `*.sql` without the header | example SQL the agent can search and read | |
| `*.md` | domain notes the agent can search and read | |
| `*.automation.yml/.yaml`, `*.procedure.yml/.yaml` | nothing: do not list them | task `database:` values add databases |
| anything else | ignored | |

Verified-query header fields: `description` (used to match the question) and
`database` (the connection to run on).

```sql
/*
  oxy:
    description: Weekly sales for all stores
    database: warehouse
*/
```

## Tools (fixed; no `tools:` key)

| Tool | Offered |
| --- | --- |
| `search`, `read`, `query`, `chart` | always, except no `chart` in an automation step with `output: { mode: sql }` (`query` takes `semantic`, `verified` or `sql`) |
| `ask_user` | in chats and evals; not where nobody can answer (scheduled runs, automation steps, Slack) |
| `explain_metric`, `find_opportunities`, `metric_sensitivity`, `predict_impact` | in runs a signed-in person started; not in scheduled runs or workspace previews |
| `list_anomalies`, `detect_anomalies`, `explain_anomaly` | in the same runs |

## Commands

| Command | Checks |
| --- | --- |
| `oxyc validate --file <path>` | offline: the shape (wrong types, a malformed `thinking`), and `databases:` / `llm.ref` against `config.yml`. Misses unknown keys (the runtime ignores them too), globs, env vars. Exit `9` on a finding. (`oxy validate` is a stub that prints this command) |
| `oxyc agentic run <path> -q "<question>" --workspace <id>` | the real build and run on the deployment, of what it has compiled (push first), streamed as it works. `--json`, `--thinking-mode extended_thinking`. A question exits `0` (answer with `oxyc agentic answer <run_id> -a "..."`); `error` / `cancelled` exit `1` |
| `oxyc evals run [<file>.test.yml] --workspace <id>` | LLM-judged evals on the deployment, against the compiled (pushed) test files and agents; with no file, every compiled `*.test.yml`; exit `9` under `--min-accuracy` |

## `.test.yml` (evals)

```yaml
target: agents/sales.agentic.yml   # workspace-relative; omit to infer it
settings:
  runs: 3                          # runs per case (default 3), used for consistency
  concurrency: 5                   # default 5
  judge_model: gpt-5-mini          # config.yml model name; use a different family
cases:
  - name: weekly-total             # optional
    prompt: "What were total sales last week?"
    expected: "Total sales were $1.2M"
    tags: [sales, critical]
```

| Detail | Value |
| --- | --- |
| Target inference | `sales.agentic.test.yml` tests `sales.agentic.yml` in the same directory |
| Target kind | must be an `.agentic.yml` |
| `tool:` on a case | parsed, not yet checked |
| Useful flags | `--tag <t>`, `--case <index-or-name>`, `--min-accuracy 0.8` (exit 1 below), `--threshold-mode average\|all`, `--format json`, `--output-json`, `-v` |

## Errors → fix

| Message | Fix |
| --- | --- |
| `no databases configured` | name a database in `databases:`, or give context views a `datasource` |
| `Oxygen couldn't connect to <name>` | the database is named but did not open: check its host, credentials and network in config.yml |
| `YAML parse error: …` | malformed YAML, a duplicate key, `thinking: false`, or an unknown `semantic_engine.vendor` |
| `invalid timezone '…'` | use an IANA name |
| `glob pattern error: …` | fix the `context:` pattern |

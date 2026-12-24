---
name: oxy-agents
description: >-
  Use when creating, editing, reviewing or debugging an Oxy agent, a `.agentic.yml` file that
  answers questions by searching its context, querying the semantic model or SQL, and charting. Triggers include "create an analytics agent", "my agent picks the wrong
  metric", "my per-state instructions are ignored", "ignored_keys", "the
  agent never uses my verified query", "the
  agent can't see a database", "which tools can an agent call", "set thinking, effort,
  budget_tokens or extended thinking", "what happened to states, validation or semantic_engine",
  "analytics vs app-builder agent", "`.agent.yml` or
  `.agentic.yml`", and validating, running (`oxyc agentic run`) or testing (`oxyc evals run`) an agent.
  Not for writing the semantic model itself (views, topics) or automations.
---

# Oxy agents (`.agentic.yml`)

An Oxy agent is one YAML file, `<name>.agentic.yml`. It gives a model your
data, your context and your instructions; the model then searches, queries and
charts until it can answer. You do not define its steps or its tools.

## There is one kind of agent

- **`.agentic.yml` is the agent.** The classic `.agent.yml` format (a single
  LLM call with custom tools) has been removed. Do not create one, and do not
  copy one from an old workspace.
- **Translating a workspace's classic agents: `oxy migrate-agents`.** Run it when a
  compile warns `classic agent format (.agent.yml) is retired` (or, on a
  deployment that has turned the refusal on, fails the revision with that message),
  or when an automation's `agent_ref` still names a `.agent.yml`. Run
  `oxy migrate-agents --dry-run --json <dir>` first: it writes nothing and lists
  every classic file, what translates (and which fields it drops, such as
  `tools: visualize` or inline `tests:`), what `cannot be mapped` (`omni_query`,
  `anonymize`, `type: routing`; such files stay in place unless `--force` drops
  the field), the `agent_ref`s and paths it would repoint, and collisions. Then run
  it without `--dry-run`, and review each new file: classic `system_instructions`
  Jinja (`{{ databases.x.dialect }}`) is passed to the model literally, and a
  classic `name:` is dropped, so the agent's id becomes its file stem.
- **There is no `kind:` field.** Every `.agentic.yml` runs the same way. A file named `app_builder.agentic.yml` is not special, and no
  `.agentic.yml` writes views or agent files: those are edited in the
  workspace's repository (`oxyc workspace clone`, or the Factory's "Work in
  your editor" panel) and pushed, which compiles them.
- **Automations are a different file.** Deterministic multi-step work is an
  automation, `.automation.yml` (`.procedure.yml` still works). `.workflow.yml`
  is no longer recognised at all. An agent is not an automation, and it
  cannot run one as an answer either.
- **Instruction-only agents use no tools.** A file with `instructions:`
  and no `databases:`, `context:` or `states:` is answered with one LLM call
  and queries nothing. Give it data and it gets the tools below.

**Use an agent** for conversational questions over data that has a semantic
model. **Use a verified query** (a `.sql` file with an `oxy:` header, below)
when one question must always get exactly the same SQL. **Use an automation**
when the steps are fixed and need no LLM to choose between them.

## How an agent answers

An agent is one model in a tool loop. It looks through its context, runs read-only
queries, and calls tools until it can answer. There are no stages to configure.

| Tool | What it does |
| --- | --- |
| `search`, `read` | the files `context:` matches: views, topics, SQL, notes |
| `query` | one read-only query: `semantic` (measures and dimensions Oxygen compiles), `verified` (a verified query by id, run as written) or raw `sql` |
| `chart` | draws a result as a line, bar, pie or scatter chart |
| `ask_user` | asks the person to settle an ambiguity; not offered where nobody can answer: scheduled runs, automation steps, Slack |
| `explain_metric`, `find_opportunities`, `metric_sensitivity`, `predict_impact` | metric-tree analysis, in runs a signed-in person started; not in scheduled runs or workspace previews |
| `list_anomalies`, `detect_anomalies`, `explain_anomaly` | anomalies, in the same runs |

The tool set is fixed; there is no `tools:` key. An automation step with
`output: { mode: sql }` returns SQL instead of an answer, so it has no `chart`.

**The database must be one Oxygen can open read-only.** An agent on any other
answers with an error that names the database; the file still compiles, with
only a warning in the server's log. Supported: Postgres,
ClickHouse, the workspace's Airhouse. Not supported: BigQuery, Snowflake,
Redshift, MySQL, Domo, MotherDuck. A Postgres login must be a least-privilege
role, not a superuser. The exception is an automation step with
`output: { mode: sql }`: on an unsupported database it can still return SQL that
the semantic model or a verified query gives, but not SQL the model wrote, which
Oxygen first checks with an empty (`LIMIT 0`) run.

These keys configured an engine that no longer exists. They still parse; the run goes on without them,
and the server logs a warning and records them on a chat's run as
`ignored_keys`:

| Key | What to do |
| --- | --- |
| `states.<any>.instructions` | put the guidance in top-level `instructions` |
| `states.<any>.max_retries` | remove it: a run has its own limits |
| `states.<not solving>.model`, `.thinking` | use `llm.model` and top-level `thinking` (`states.solving.model` / `.thinking` still apply) |
| `runtime` | remove it (`fsm` is recorded as ignored; `react` changes nothing) |
| `validation` | remove it: no result checks run |
| `semantic_engine` | remove it: queries go only to the views in `context:` |
| `llm.max_tokens`, `llm.advisor` | applied on Anthropic models; ignored on OpenAI and OpenAI-compatible |
| automation files in `context:` | remove them (recorded as `context (automations)`): an automation cannot be run as an answer |

Everything else (`instructions`, `timezone`, `databases`, the rest of
`context`, `llm`, `thinking`, `llm.extended_thinking`) is honoured. **Write new
agents without the ignored keys.**

## Minimal file

```yaml
llm:
  ref: claude            # a `name:` under config.yml `models:`
context:
  - ./semantics/**/*.view.yml
  - ./semantics/**/*.topic.yml
```

That is enough when the views declare a `datasource`. The agent can query
every database its context references. The full annotated file is
[templates/agentic-template.yml](templates/agentic-template.yml).

Top-level keys: `instructions`, `timezone`, `databases`, `context`, `llm`,
`thinking`. All are optional.
**Unknown keys are ignored silently at every level**, by the runtime and by
both validators. A typo such as `instruction:` costs you the setting
with no error.

## The fields that matter

**`instructions`** are the agent's system prompt. Use them for the persona, business conventions ("fiscal year starts
in February", "customer means the `customers` view"), which views or topics to
prefer, and any SQL style rules. They are the only guidance the model
gets.

**`timezone`** is an IANA name used for "today", "yesterday" and "last week".
It falls back to config.yml's `timezone:`, then UTC. An invalid name fails the
run.

**`databases`** lists names from config.yml `databases:`. The agent can query
exactly these plus every database its context files reference: a view's
`datasource` (or `data_source`), a verified query's `database:`, or an
automation task's `database:` (so removing an automation from `context:` can
remove a database). There is **no fallback to every database in config.yml**. With none at all, the run fails with `no databases configured`.

**`context`** takes globs relative to the **workspace root**, whatever directory the
`.agentic.yml` sits in: an agent in `agents/` still writes `./semantics/**`, never
`../semantics/**`. Each match is bucketed by its file name:

| Matches | Becomes |
| --- | --- |
| `*.view.yml`, `*.topic.yml` | the semantic catalog |
| `*.sql` with an `oxy:` header | a **verified query**, listed in the prompt and run verbatim when chosen |
| `*.sql` without the header | example SQL the agent can search and read |
| `*.md` | domain notes the agent can search and read |
| `*.automation.yml`, `*.procedure.yml` | nothing: **don't list them** (their `database:` values still add databases) |
| anything else | ignored |

A verified query opts in with a leading comment block:

```sql
/*
  oxy:
    description: Monthly revenue by region
    database: warehouse
*/
SELECT ...
```

Without the header, the same file is only a style hint. Context files under a
dot-directory, `build/`, `dist/`, `target/` or `node_modules/`, or with
`.test.` in the name, are not deployed, so a glob that works on your machine
can come back empty in the cloud.

**`llm`** picks the model.

- `ref` names a model in config.yml `models:`, and the vendor, API key and base
  URL come from that entry. In the cloud the key is a workspace secret, so
  prefer `ref`.
- With neither `ref` nor `model`, the first model in config.yml is used.
- `model` overrides only the model ID. On its own (no `ref`) it uses
  `api_key` or the server's `ANTHROPIC_API_KEY` / `OPENAI_API_KEY`.
- `vendor` (`anthropic`, `open_ai`, `open_ai_compat`) overrides the ref's wire
  protocol. Use `open_ai_compat` for gateways that serve only
  `/chat/completions`.
- Google/Gemini models are not supported in agents.

## Thinking and models

The first of these that is set wins: `states.solving.thinking` (older files),
`llm.thinking`, top-level `thinking`. With none, the model thinks adaptively. Set it at
the top level.

| Form | Meaning |
| --- | --- |
| `adaptive` | the model decides when and how much to think |
| `disabled` | no thinking (bare or quoted; **never** `false`, which is a parse error) |
| `effort:high` or `{effort: high}` | depth hint: `low`, `medium`, `high`, `xhigh`, `max` |
| `{budget_tokens: 10000}` | hard token ceiling (Claude 4.6 and earlier) |

How each provider treats these forms:

- **Anthropic.** `adaptive` and `effort` are native from Claude 4.6, and
  `xhigh` from 4.7. Claude 4.7 and later **reject** `budget_tokens`, so Oxy
  sends it as the nearest effort level and logs a warning. On older models it
  goes the other way: `adaptive` and `effort` become a token budget, and
  `xhigh` becomes `high`. Write `effort` on current models.
- **OpenAI** (`open_ai`, Responses API). `effort` maps to reasoning effort,
  with `xhigh` and `max` sent as `high`. `adaptive` leaves the model's default
  effort. `budget_tokens` is ignored.
- **`open_ai_compat`.** Any setting other than `disabled` adds a
  chain-of-thought instruction to the prompt, because there is no native
  control.

A string that isn't one of the forms above (`thinking: enabled`,
`thinking: high`) silently means **disabled**. An unknown effort level
silently means `medium`.

`llm.extended_thinking: {model, thinking}` is used while the user has the
**extended thinking** toggle on (`--thinking-mode extended_thinking` from the
CLI). It replaces the model and the thinking setting. Without the block, the toggle changes nothing.

Leave `llm.max_tokens` unset unless you need a hard cap. When it is unset, Oxy
uses 4,096 without thinking and 16,384 (or the budget plus 4,096) with
thinking. A value you set is used as-is, and thinking tokens count against it.
It applies to Anthropic models only.

## Validate, run, test

```bash
oxyc validate --file agents/sales.agentic.yml   # offline: shape, databases:, llm.ref
oxyc agentic run agents/sales.agentic.yml -q "Revenue by region last quarter?" --workspace <id>
oxyc evals run agents/sales.agentic.test.yml --workspace <id>   # LLM-judged evals, on the deployment
```

- **`oxyc validate` checks the shape and the references.** It catches a bad
  shape (a malformed `thinking`, a wrong type, a duplicate key) and a
  `databases:` entry or `llm.ref` that names nothing in `config.yml`. It does
  not expand globs, read `${VAR}` placeholders, check rule names or timezones,
  or notice unknown keys (the runtime ignores them too). The Rust
  `oxy validate` is gone; use `oxyc validate`.
- **The first full check is a run.** `oxyc agentic run <path> -q "<question>"
  --workspace <id>` runs the agent on the deployment and streams each tool call. It
  runs what the workspace has compiled (push first), not your checkout, and
  each run opens a chat thread in your history. Add `--json` for JSONL events,
  or `--thinking-mode extended_thinking`. A run that stops to ask something
  exits `0` with the question; answer it with `oxyc agentic answer <run_id>
  --answer "..."` and follow the rest with `oxyc agentic events <run_id>`. An
  `error` or `cancelled` run exits `1`. (The Rust `oxy agentic run` ran a local
  file against `OXY_DATABASE_URL`; it is gone, so use this command.)
- **`oxyc evals run`** runs `.test.yml` evals against an agent on the
  deployment and scores each case with an LLM judge. It runs what the workspace
  has compiled (push first), not your checkout, and exits `9` under
  `--min-accuracy`. The format and flags are in
  [references/quick-reference.md](references/quick-reference.md) and the
  `oxy-evals` skill.

To point an editor at the schema, start the file with:

```yaml
# yaml-language-server: $schema=https://raw.githubusercontent.com/oxy-hq/oxygen/refs/heads/main/json-schemas/agentic.json
```

## Pitfalls

| Symptom | Cause | Fix |
| --- | --- | --- |
| `no databases configured` | nothing in `databases:` and no context file references a database | add a name from config.yml, or views with `datasource` |
| agent can't see a table it "should" | the agent only reaches databases it declares or references | add it to `databases:` |
| wrong model answers, or an auth error on the first question | `llm.ref` is not a `name:` in config.yml, so the agent fell back to a built-in Claude model and the server's `ANTHROPIC_API_KEY`; or the model's key secret is unset | fix the name; set the key |
| per-state `instructions` never take effect | they are ignored | move them to the top-level `instructions:` |
| `max_retries`, `validation` or an automation in `context:` changes nothing | they are ignored (recorded as `ignored_keys` on the run) | remove them |
| verified query never chosen | `.sql` has no `oxy:` header, or isn't matched by `context:` | add the header and a `description`; check the glob |
| state override does nothing | only `states.solving.model` / `.thinking` are read | set `llm` / top-level `thinking` instead |
| thinking silently off | `thinking: enabled` or another unknown string | use one of the forms above |
| `thinking: false` rejected | boolean, not a mode | `thinking: disabled` |
| `invalid timezone '…'` | not an IANA name | e.g. `America/New_York`, `UTC` |
| agent missing in the cloud, fine locally | `.agentic.yaml` extension, a dot-directory/`build/` path, or `.test.` in the name | rename or move it |

## Read next

- [references/quick-reference.md](references/quick-reference.md): every field,
  default, rule and parameter in tables, plus the `.test.yml` format.
- [templates/agentic-template.yml](templates/agentic-template.yml): an annotated
  starter file that validates against the schema.
- Related skills: **oxy-semantic-modeling** for the views and topics an agent
  queries, **oxy-evals** for writing and repairing `.test.yml` evals, and
  **oxy-automations** for automations.

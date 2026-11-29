# BIRD Mini-Dev data loader

Design: `internal-docs/agent-engine-runtime.md` (section "Eval suite: BIRD Mini-Dev subset").
Latest report: `evals/bird/reports/2026-11-20-react-vs-fsm.md` (react vs FSM); FSM baseline:
`evals/bird/reports/2026-11-18-fsm-baseline.md`.

Fetches BIRD Mini-Dev, splits its single Postgres dump into one database per BIRD
DB, and loads four of them into a local Docker Postgres. Python 3.11+, stdlib only.

Downloaded data is cached in `~/.cache/oxy-evals/bird/` and is never committed
(BIRD is CC BY-SA 4.0).

```bash
python3 evals/bird/bird.py fetch          # ~800 MB zip + question jsonl, size and sha256 checked
python3 evals/bird/bird.py load           # container oxy-bird-pg, port 15433; --fresh re-creates DBs
python3 evals/bird/bird.py smoke          # as bird_ro: row counts, DELETE denied, gold SQL runs
```

- Databases: `bird_financial`, `bird_debit_card_specializing`, `bird_california_schools`,
  `bird_formula_1`. Superuser `postgres`/`postgres`; read-only role `bird_ro`/`bird_ro`
  (read-only: CONNECT, TEMP, SELECT; `statement_timeout` 60 s, set by `load`). Port 15433 avoids `oxy start`'s own Postgres on 15432.
- `smoke` tolerates only the cross-dialect gold-SQL failures the Hugging Face manifest
  lists (question ids 132, 172, 175, 177, 184, 185, 216).

## Unit tests

From the repo root:

```bash
python3 -m unittest discover -s evals/bird/tests -t evals/bird
```

## Eval workspace

`evals/bird/` is itself an Oxy workspace: `config.yml` declares the four
`bird_<db>` Postgres databases (read-only role `bird_ro`, loopback port 15433) and one
model, `eval-model`. Each `<db>.agentic.yml` is the FSM arm: an analytics agent on that
database with `llm.ref: eval-model`, no FSM overrides and `runtime: fsm` (without the key,
`oxy test` runs an agent on react). Semantic models go in `evals/bird/<db>/`.

```bash
export BIRD_PG_PASSWORD=bird_ro
export ANTHROPIC_API_KEY=...
python3 evals/bird/bird.py gen-cases --runtime fsm   # rewrites <db>.test.yml (1 run per case)
cd evals/bird && ../../target/debug/oxy dev test financial.test.yml --case 0 --format json
```

- `eval-model` is `claude-sonnet-5-5`, which is `agentic_llm::constants::DEFAULT_MODEL`: what an
  analytics agent with no `llm.ref` runs on today. `eval-model` in `config.yml` is the one place
  to change it. Reports before 2026-11-22 ran on `claude-opus-4-8`.
- The answer judge sets no model, so it uses the workspace default: `judge-model`, the first entry
  in `config.yml`, kept on `claude-opus-4-8` so grading stays the same across reports. Keep it
  first.
- The `<db>.test.yml` files are generated and committed; do not edit them. Cases listed in
  `disputed.json` (question ids) are left out. A milestone run regenerates with
  `gen-cases --runs 3` and does not commit that.
- BIRD's `evidence` field is never written into a test file: the agent gets the bare question.

## The react arm and the comparison

**`gen-cases` and `report` default to the react arm**, as `oxy test` defaults to react;
`--runtime fsm` selects the FSM arm. `<db>.react.agentic.yml` is its FSM file with
`runtime: react` in place of `runtime: fsm` (a test checks that nothing else differs).
`gen-cases` (or `--runtime react`) writes only `<db>.react.test.yml` (suite `bird-react-<db>`,
same cases); the FSM files stay as they are. Run it the same way, from `evals/bird`:

```bash
../../target/debug/oxy dev test financial.react.test.yml --output-json   # -> financial.react.test.results.json
python3 evals/bird/bird.py report --dir <dir> --model ... --price-in ... --price-out ...
python3 evals/bird/bird.py compare --fsm-dir <dir> --react-dir <dir> --model ... --price-in ... --price-out ...
```

- The semantic arm: `<db>.semantic.agentic.yml` is the react file plus `semantic_only: true`
  (a test pins that), so react may run only SQL the semantic model compiles. `gen-cases
  --runtime semantic` writes `<db>.semantic.test.yml`; `report --runtime semantic`, and
  `compare --react-arm semantic --react-dir <dir>` against the FSM. Its records say `react`.
- Every record carries `runtime`, read from the run's `RuntimeSelected` event, which both
  runtimes send on the harness: it is the runtime that ran, so an agent with no `runtime:` key
  that fell back to the FSM records `fsm`. A record without the field is `fsm`, which is how the
  archived baseline loads.
  `load_results` raises when a record disagrees with the requested runtime; a run that failed
  before answering records none and is exempt.
- A react run's answer SQL is its `AnswerResult` (the result the answer cites), which arrives
  after the core `Done`; it pins `final_sql`. The FSM keeps the last successful query.
- Turns and tokens: "turns" is the LLM calls per question (one `LlmStart` each) for both runtimes:
  an FSM question runs several states and tool rounds, a react question one call per loop turn.
  Median turns is over runs that produced a measurement. Output and cache tokens come from
  `LlmEnd` in both. Input: a react `LlmEnd` carries the provider's uncached input (`input_tokens`),
  and the react `LlmStart` estimate is not counted; the FSM reports prompt size on `LlmStart`
  (an estimate on the first round, then the previous round's provider uncached input plus its
  output plus an estimate for the tool results), so the two inputs are close, not identical in
  meaning. The react `LlmEnd.duration_ms` is the model call's wall time (retry backoff included), so the
  Timing section works; TTFT shows `n/a (react)` when no round streamed a token.
- Each record carries the `model` its LLM calls reported. `report` and `compare` print it, the
  judge model, and the `thinking:` keys in the agent files and `config.yml` (none set means the
  solving state's default, adaptive; read from this checkout, not from the run). `report` and
  `compare` refuse when any recorded model differs from `--model`; `compare` also refuses when the
  arms' recorded models differ. Archived records have none and read `unrecorded`, which passes
  (it cannot be checked) and is printed.
- `compare` prints per-db and pooled tables (answer accuracy, EX, Soft-F1, median latency,
  median turns, tokens, cost) and the question ids whose judge verdicts differ.

## Frozen FSM references

Two FSM artifacts stay as they are until the FSM is deleted (Phase 5 of
`internal-docs/agent-engine-runtime.md`). Do not regenerate or edit them:

- `reports/2026-11-18-fsm-baseline.md`, the FSM baseline every later report compares against.
- `tests/fixtures/fsm_archive/`, three FSM records in the shape that run wrote (no `runtime`
  or `model` field), which the report tests load to pin how an archived record reads.

## Memory passes (react only)

A react run reads notes from `OXY_EVAL_MEMORY_READ` and appends to `OXY_EVAL_MEMORY_WRITE`
(JSON lines, one fact per line). Use one notes file per database. A pass that only writes
starts cold. A pass that only reads gets no `remember`/`forget` tools and no reflection turn,
so it does not learn from itself and pays no reflection cost. With writes on, a run that made
3 queries, or had one fail, gets one more model turn that may save notes; its `LlmEnd` has
`state: react_reflect`. The protocol is in `internal-docs/agent-engine-runtime.md`, "Memory
per user".

```bash
# 1. cold: learn on every question
OXY_EVAL_MEMORY_WRITE=$OUT/financial.notes.jsonl oxy dev test financial.semantic.test.yml --output-json
# 2. warm repeat: the same questions, reading what pass 1 saved
OXY_EVAL_MEMORY_READ=$OUT/financial.notes.jsonl oxy dev test financial.semantic.test.yml --output-json
# 3. transfer: learn on half a, test on half b
python3 evals/bird/bird.py gen-cases --runtime semantic --half a   # and --half b
OXY_EVAL_MEMORY_WRITE=$OUT/financial.a.jsonl oxy dev test financial.semantic.half-a.test.yml --output-json
OXY_EVAL_MEMORY_READ=$OUT/financial.a.jsonl oxy dev test financial.semantic.half-b.test.yml --output-json
```

Half files are generated. Do not commit them.

**Merge step.** After a pass that wrote notes, `oxy dev test` merges the file once when the prompt
cannot list every note (it lists at most 40 notes and 4,000 characters, newest first). One
call on the agent's model rewrites the live notes into a shorter list, aiming at 3,000
characters. The code rejects a reply that overflows the prompt or has a note over 600
characters, tells the model why, and asks again, up to three replies. If all three fail, it
writes nothing. Each merge is recorded in `<notes>.merges.jsonl` beside the notes, with its
tokens and cost, apart from the answers' cost. To merge an existing file without running
questions, point the write variable at a copy and run a test file with `cases: []`.

## Regrade without re-running the agent

A change to the grader (judge prompt, gold-SQL timeout, SKIP rule) is applied to an execution-graded
existing run by grading its recorded outputs again. Only the gold SQL, the agent's final SQL
and the judge run; the cost is the judge calls (about 160 for the full suite), not the agent's.
Results files are overwritten by `--output-json`, so regrade from a copy:

```bash
cd evals/bird && ../../target/debug/oxy dev test financial.test.yml \
  --regrade ~/somewhere/financial.test.results.json --output-json
```

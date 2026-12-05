# `experiments/`

Throwaway measurement harnesses. Each subdirectory is **its own cargo
workspace**, and `experiments` is in the root `Cargo.toml`'s `exclude` list.

That is the whole point of the directory. An experiment usually exists to price
something the product does not depend on — a second JS engine, a different
serialization format, another warehouse client — and if it were a workspace
member then:

- its dependencies would enter the product dependency graph and `workspace-hack`
  (so `just hakari` would churn, and every crate would rebuild);
- it would be subject to `crate-layers.toml` tiering, which classifies product
  crates and has nothing to say about a benchmark;
- `just test` / CI would pay to build and link it on every run, which for a
  harness that links a JS engine is a multi-hundred-MB link nobody asked for.

So: not a member, excluded by name, and built on its own.

```bash
cd experiments/<name>
cargo build && cargo run
```

> Not to be confused with [`internal-docs/experiments.md`](../internal-docs/experiments.md),
> which is the **product** A/B experimentation platform (`/ide/experiments`). This
> directory is engineering scratch work. The names collide; the subjects do not.

How to run one so the result is trustworthy — and the ways these go wrong — is
[`internal-docs/evaluating-a-dependency.md`](../internal-docs/evaluating-a-dependency.md).

## What belongs here

A harness whose output is a **number or a behaviour that settles a question**,
written to be read once alongside the doc that cites it. Each one names that doc
in its crate-level comment.

## What does not

Anything the product imports, anything a CI check should enforce, and anything
whose conclusion has already landed — once the decision is recorded in
`internal-docs/` and at the code seam it affects, the harness is free to be
deleted. Git keeps it.

## Current

| Experiment | Question | Written up in |
| --- | --- | --- |
| [`js-engine-eval`](./js-engine-eval) | Can `awslabs/llrt` replace `deno_core` for Oxy Functions, and would the QuickJS engine underneath it buy anything? (No, and no.) | [`internal-docs/2026-12-05-llrt-deno-core-evaluation.md`](../internal-docs/2026-12-05-llrt-deno-core-evaluation.md) |

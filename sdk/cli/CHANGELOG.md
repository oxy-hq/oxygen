# Changelog

All notable changes to `oxyc` (`@oxy-hq/cli`) are recorded here. Earlier releases are in the
repository's root `CHANGELOG.md`, which is generated from pull request titles.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/).

## [Unreleased]

### Added

- **`oxyc pipeline status | run | reset | rewind`** for an app pipeline (an `oxy-app.json`
  `pipelines` entry) in one app environment (`--app-env`, production by default).
  - `status` shows each pipeline's queued or running runs, its last run with its error, the
    schedule's next fire, and per resource whether a cursor is kept and its size, never the
    cursor itself.
  - `run` starts an incremental run now. While one is already queued or running it starts
    nothing, names that run and exits 0.
  - `reset` drops every table of the pipeline. It prints the tables first and asks; with no
    terminal it needs `--yes` and exits 8 without it.
  - `rewind` sets a cursor (`--cursor <json>`) or clears it (`--clear`) for the named
    resources. `--force` overrides the refusal when a re-pull would land rows twice.

  The verbs need a deployment that serves the pipeline status and run routes.

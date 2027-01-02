# Changelog

All notable changes to `oxyc` (`@oxy-hq/cli`) are recorded here. Earlier releases are in the
repository's root `CHANGELOG.md`, which is generated from pull request titles.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/).

## [Unreleased]

### Added

- `oxyc pipeline tables <org>/<app> <pipeline>` reads back what an app pipeline landed in an
  environment's Airhouse schema (staff). For each table, it shows the rows, distinct keys and
  duplicated keys, with up to 100 of the duplicated keys. `--keys` adds one page of the root
  table's distinct key values: at most 10,000, paged with `--offset` and `--limit`. `--json` and
  `--md` change the output. It takes no SQL. The server builds and checks each statement, runs it
  on a read-only Airhouse credential, and audits the read. This is how a sandbox such as
  `dev-<handle>` is compared with production, key by key.

### Fixed

- `oxyc validate` and `oxyc publish` refuse a pipeline column `dataType` the page loader does not
  know, and name the right one: `` `bigint` → use `big_int` ``. Before, `bigint` passed validate and
  the pipeline's first run failed with `column_type_unknown`. The accepted names are `text`,
  `double`, `bool`, `timestamp`, `date`, `time`, `big_int`, `binary`, `json` and `wei`; the server
  refuses any other at publish too.
- `oxyc pipeline` says it needs Oxy staff access (a platform App Operator grant). Its help and the
  README said an app's own admins could use it; they can't yet, and get it in a later phase. A bare
  403 from the app lookup or a pipeline route now says that, and still exits 4.
- `oxyc pipeline status` shows why a run's page is failing: a `page error:` line under a live run and
  under the last run, with the code, the resource, the attempt and when, and the error's line
  (credentials redacted). Before, a run whose page kept failing showed `queued` and nothing else until
  it ended. A page that then succeeds clears the line. `--json` carries it as `lastPageError` on each run; a server that predates it sends none,
  and no line is printed.

## [0.16.0] - 2026-12-30

### Added

Four commands that open a custom app from its checkout, on rows made up from its data model. They
need no login and no deployment, and none of the customer's data is read.

- **`oxyc demo`** opens the app with its own functions and tables running, so every button works.
  `--press` has a machine press what can be pressed and says what does not work; `--shots <folder>`
  saves a picture of the screens, desk and phone.
- **`oxyc model check`** names the screens that a data model change breaks, with file and line, and
  the apps that read a number it changes. Exits 9 when a screen will fail.
- **`oxyc compare [old] [new]`** puts the numbers of two versions of an app side by side.
- **`oxyc first-user`** has your own Claude do the customer's job on the screen, and says where it
  got stuck. It uses your Claude plan.

The first run fetches what it needs from npm, about 150 MB, once.

### Changed

- `oxyc demo` was taken as `oxyc launch demo`, a customer called "demo". It is a command now.

### Fixed

- `oxyc` ends only once its answer has left it. On a Mac `oxyc validate --json | ...` was cut at
  64 KB when it ended with an error.

## [0.15.0] - 2026-12-30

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

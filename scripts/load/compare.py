#!/usr/bin/env python3
"""Compare a load run against a baseline: the loop that keeps scalability work honest.

    python3 scripts/load/compare.py target/load/latest.json scripts/load/baselines/local.json

Prints one line per endpoint and exits 1 when anything regressed, 0 otherwise, so it can
gate a CI job or a `just` recipe. A run is compared only with a baseline of the same
profile and rate: numbers from different loads say nothing about each other.

What counts as a regression (internal-docs/load-testing.md, "Reading a comparison"):
- p95 slower by more than both REL (20%) and ABS (25 ms). Both, because a 2 ms endpoint
  doubling is noise and a 3 s endpoint gaining 25 ms is too.
- failed rate up by more than 0.5 points. Any failure is a bug; the margin is for a
  single unlucky request in a short run.
- shed rate up by more than 2 points: the system turning work away sooner than it did.
- an endpoint the baseline measured that this run did not reach at all.

`--write` replaces the baseline with the run once you have decided the new numbers are
the new normal (an improvement landed, or a regression was accepted on purpose). Commit
that file in the PR that moved the numbers, saying why.
"""

from __future__ import annotations

import argparse
import json
import shutil
import sys
from pathlib import Path

REL = 0.20
ABS_MS = 25.0
FAILED_PTS = 0.005
SHED_PTS = 0.02


def compare(run: dict, base: dict) -> tuple[list[str], list[str]]:
    """(lines to print, regressions). Raises ValueError when the two are not comparable."""
    for key in ("profile", "rate"):
        if run.get(key) != base.get(key):
            raise ValueError(
                f"not comparable: run {key}={run.get(key)!r}, baseline {key}={base.get(key)!r}"
            )
    lines: list[str] = []
    regressions: list[str] = []
    for name in sorted(set(base["endpoints"]) | set(run["endpoints"])):
        line, regression = judge(name, base["endpoints"].get(name), run["endpoints"].get(name))
        lines.append(line)
        if regression:
            regressions.append(regression)
    return lines, regressions


def judge(name: str, b: dict | None, r: dict | None) -> tuple[str, str | None]:
    """One endpoint's line, and its regression if it has one."""
    if b is None:
        return f"  new      {name}: p95 {r['p95']} ms (no baseline)", None
    if r is None:
        msg = f"{name}: measured in the baseline, not reached in this run"
        return f"  MISSING  {msg}", msg
    found = problems(b, r)
    if found:
        msg = f"{name}: {'; '.join(found)}"
        return f"  WORSE    {msg}", msg
    delta = r["p95"] - b["p95"]
    tag = "better " if -delta > ABS_MS and -delta > b["p95"] * REL else "same   "
    return f"  {tag}  {name}: p95 {b['p95']} → {r['p95']} ms ({delta:+.1f} ms)", None


def problems(b: dict, r: dict) -> list[str]:
    """What got worse between a baseline endpoint and a run's, by the module's rules."""
    found = []
    delta = r["p95"] - b["p95"]
    if delta > ABS_MS and delta > b["p95"] * REL:
        found.append(f"p95 {b['p95']} → {r['p95']} ms (+{delta / max(b['p95'], 1e-9):.0%})")
    if r["failed"] - b["failed"] > FAILED_PTS:
        found.append(f"failed {b['failed']:.1%} → {r['failed']:.1%}")
    if r["shed"] - b["shed"] > SHED_PTS:
        found.append(f"shed {b['shed']:.1%} → {r['shed']:.1%}")
    return found


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("run", type=Path)
    ap.add_argument("baseline", type=Path)
    ap.add_argument("--write", action="store_true", help="make this run the new baseline")
    args = ap.parse_args(argv)

    run = json.loads(args.run.read_text())
    if args.write:
        args.baseline.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(args.run, args.baseline)
        print(f"baseline written: {args.baseline}")
        return 0
    if not args.baseline.exists():
        print(f"no baseline at {args.baseline}; record one with --write", file=sys.stderr)
        return 2
    base = json.loads(args.baseline.read_text())
    try:
        lines, regressions = compare(run, base)
    except ValueError as e:
        print(e, file=sys.stderr)
        return 2
    print(f"{run['profile']} @ {run['rate']}/s · baseline {base.get('at')} ({base.get('commit')})")
    print("\n".join(lines))
    if regressions:
        print(f"\n{len(regressions)} regression(s).")
        return 1
    print("\nno regressions.")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

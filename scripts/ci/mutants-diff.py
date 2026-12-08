#!/usr/bin/env python3
"""Mutation-test the Rust a change touched, and report what its tests miss.

A green test run says the tests pass. It does not say they would fail if the
code were wrong, and code written by an agent is the case where that gap
matters most: a test can pass for the wrong reason and look exactly like one
that passes for the right one. cargo-mutants closes it by making small changes
to the code (a `>` becomes `>=`, a function returns `Default::default()`) and
checking that some test fails. A *missed* mutant is a change no test noticed.

This runs it on the lines a diff touched, never the whole tree, in the crates
listed in `scripts/ci/mutants-scope.txt` (or every crate with `--all`).

Report-only on purpose. Exit codes:

  0  measured: the report says what was caught and missed, missed ones included
  1  not measured: a git, cargo or cargo-mutants failure. Never read as "no
     missed mutants" (a filter's silence is not a success).

Local use is `just mutants`. It mutates the working tree in place and restores
it, so do not edit the crates under test while it runs.
"""

from __future__ import annotations

import argparse
import fnmatch
import math
import os
import signal
import subprocess
import sys
import tomllib
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCOPE_FILE = ROOT / "scripts/ci/mutants-scope.txt"

# cargo-mutants' documented exit codes: 2 = some mutants missed, 3 = some timed
# out. Both are measurements. Anything else (1 usage, 4 baseline tests failed,
# 70 internal error, or a refused stale diff) means nothing was measured.
MEASURED_EXIT_CODES = {0, 2, 3}

MAX_LISTED = 60


def run(cmd: list[str], **kw) -> subprocess.CompletedProcess:
    return subprocess.run(cmd, cwd=ROOT, text=True, **kw)


def git(*args: str) -> str:
    out = run(["git", *args], capture_output=True)
    if out.returncode != 0:
        sys.exit(f"git {' '.join(args)} failed: {out.stderr.strip()}")
    return out.stdout


def load_scope() -> list[str]:
    lines = SCOPE_FILE.read_text().splitlines()
    return [l.strip().rstrip("/") for l in lines if l.strip() and not l.startswith("#")]


def in_scope(path: str, scope: list[str]) -> bool:
    for entry in scope:
        if entry.endswith("*"):
            crate_dir = path.split("/src/", 1)[0]
            if fnmatch.fnmatch(crate_dir, entry):
                return True
        elif path.startswith(entry + "/"):
            return True
    return False


def is_test_file(path: str) -> bool:
    name = Path(path).name
    return (
        "/tests/" in path
        or "/benches/" in path
        or "/examples/" in path
        or name in {"tests.rs", "test.rs", "build.rs"}
        or name.endswith("_tests.rs")
        or name.endswith("_test.rs")
    )


def package_of(path: str) -> str | None:
    """The package whose manifest is nearest above `path`."""
    d = (ROOT / path).parent
    while d != ROOT and ROOT in d.parents:
        manifest = d / "Cargo.toml"
        if manifest.is_file():
            data = tomllib.loads(manifest.read_text())
            pkg = data.get("package", {})
            return pkg.get("name")
        d = d.parent
    return None


def changed_sources(base: str, scope: list[str] | None) -> tuple[str, list[str], list[str]]:
    """The merge base, the changed source files, and the pathspec for their diff.

    Rename detection stays on (`-M`), and renames are kept (`R`): a file moved
    and edited is mutated on its edited lines only, and a pure move contributes
    no hunks at all. The pathspec holds each renamed file's OLD path too:
    limited to the new path, git cannot pair the two, and the rename turns
    back into a whole-file add that mutates code nobody changed.
    """
    merge_base = git("merge-base", base, "HEAD").strip()
    status = git(
        "diff", "-M", "--name-status", "--diff-filter=AMR", merge_base, "--", "*.rs"
    ).splitlines()
    picked: list[str] = []
    pathspec: list[str] = []
    for line in status:
        fields = line.split("\t")
        new = fields[-1]
        if "/src/" in new and not is_test_file(new) and (scope is None or in_scope(new, scope)):
            picked.append(new)
            pathspec.extend(fields[1:])  # old and new for a rename, the one path otherwise
    return merge_base, picked, pathspec


def mutants_cmd(packages: list[str], diff: Path, out: Path, all_tests: bool) -> list[str]:
    cmd = ["cargo", "mutants", "--in-diff", str(diff), "--no-shuffle", "-o", str(out)]
    for p in packages:
        cmd += ["-p", p]
    # Only the mutated package's tests: the workspace's would relink every
    # integration binary per mutant.
    cmd += ["--test-workspace=false", "--test-tool", "nextest"]
    # Every feature on. Much of this code sits behind a crate feature
    # (airhouse's `stats`, `broker` and `provisioner` are `admin`-only), and a
    # default-feature build compiles a mutant there out of existence: the build
    # passes, the tests pass, and it is reported as MISSED. The first trial,
    # on an `airhouse` diff, reported 95 of 95 missed that way, with 1 of the
    # crate's 135 unit tests running.
    cmd += ["--all-features"]
    if not all_tests:
        # Unit tests share one binary per crate, so a mutant costs one
        # incremental rebuild and one link. A mutant only an integration test
        # catches is reported as missed; the report says so. `--cargo-arg`,
        # not `--cargo-test-arg`: the latter leaves the build step
        # (`nextest run --no-run`) compiling every integration binary too.
        cmd += ["--cargo-arg=--lib"]
    return cmd


def read_list(out: Path, name: str) -> list[str]:
    f = out / "mutants.out" / name
    return [l for l in f.read_text().splitlines() if l.strip()] if f.is_file() else []


def run_with_budget(cmd: list[str], budget_minutes: float | None) -> tuple[int, bool]:
    """Run cargo-mutants; past the budget, interrupt it and keep what finished.

    Returns (exit code, cut short). cargo-mutants writes each outcome as it
    goes, so an interrupted run still leaves a partial mutants.out to report,
    where a job timeout would leave nothing.
    """
    proc = subprocess.Popen(cmd, cwd=ROOT, start_new_session=True)
    try:
        return proc.wait(timeout=budget_minutes * 60 if budget_minutes else None), False
    except subprocess.TimeoutExpired:
        print(f"::warning::mutation budget of {budget_minutes} min spent; stopping", file=sys.stderr)
        # SIGINT, as Ctrl-C: cargo-mutants stops its children and, in place,
        # puts the mutated file back before it exits.
        os.killpg(proc.pid, signal.SIGINT)
        try:
            proc.wait(timeout=120)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            proc.wait()
        return proc.returncode, True


def report(
    out: Path,
    packages: list[str],
    shard: str | None,
    all_tests: bool,
    total: int,
    cut_short: bool = False,
) -> str:
    caught = read_list(out, "caught.txt")
    missed = read_list(out, "missed.txt")
    timeout = read_list(out, "timeout.txt")
    unviable = read_list(out, "unviable.txt")
    tested = len(caught) + len(missed) + len(timeout)
    score = f"{100 * (len(caught) + len(timeout)) / tested:.0f}%" if tested else "n/a"

    lines = [
        "## Mutation report (changed lines only)",
        "",
        f"Crates: {', '.join(f'`{p}`' for p in packages)}",
        "",
        "| Caught | Missed | Timed out | Unviable | Score |",
        "| --- | --- | --- | --- | --- |",
        f"| {len(caught)} | {len(missed)} | {len(timeout)} | {len(unviable)} | {score} |",
        "",
    ]
    if cut_short:
        lines += [
            f"**Cut short:** the time budget ran out after {tested + len(unviable)} of "
            f"{total} mutants. The counts above are those that finished.",
            "",
        ]
    if shard:
        lines += [
            f"Only shard {shard} of the {total} mutants ran, to keep the job inside "
            "its time limit. Run `just mutants` locally for the rest.",
            "",
        ]
    if missed:
        by_file: dict[str, list[str]] = defaultdict(list)
        for m in missed:
            by_file[m.split(":", 1)[0]].append(m)
        lines += [
            "### Missed: the code changed and no test failed",
            "",
            "Each line is a change to this PR's code that every test still passed. "
            "Either a test is missing, or one asserts less than it looks like it does.",
            "",
            "```",
        ]
        shown = 0
        for f in sorted(by_file):
            for m in by_file[f]:
                if shown < MAX_LISTED:
                    lines.append(m)
                shown += 1
        lines.append("```")
        if shown > MAX_LISTED:
            lines.append(f"\n…and {shown - MAX_LISTED} more in `mutants.out/missed.txt`.")
        lines.append("")
    elif tested:
        lines += ["Every mutant in the changed code was caught.", ""]
    # On a full run, any all-missed result warns: a small change under a
    # feature gate gives 1-4 mutants, all compiled out. Only a run the budget
    # cut off needs five, so its first couple of misses don't raise it.
    if missed and not caught and not timeout and (not cut_short or len(missed) >= 5):
        lines += [
            "> [!WARNING]",
            "> Every mutant was missed and none caught. That is more often a build that "
            "never compiled the mutated code (a feature gate, a `cfg`) than tests that "
            "catch nothing. Check one log in `mutants.out/log/` for how many tests ran.",
            "",
        ]
    if not all_tests:
        lines += [
            "_Unit tests (`--lib`) only. A mutant that only an integration test "
            "catches shows as missed; `just mutants --all-tests` checks those._",
            "",
        ]
    if os.environ.get("OXY_DATABASE_URL"):
        lines += [
            "_A test that needs a backend this run could not reach (in CI: ClickHouse, "
            "MySQL, object storage) skips, and a skip counts as a pass, so a mutant "
            "only it would catch shows as missed._",
        ]
    else:
        lines += [
            "_`OXY_DATABASE_URL` was unset, so every DB-backed test skipped and counted "
            "as a pass: a mutant only such a test would catch shows as missed._",
        ]
    return "\n".join(lines) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--base", default="origin/main", help="compare against this ref's merge base")
    ap.add_argument("--all", action="store_true", help="every crate, not just mutants-scope.txt")
    ap.add_argument("--all-tests", action="store_true", help="run integration tests too, not just --lib")
    ap.add_argument("--max", type=int, default=250, help="above this many mutants, run one shard")
    ap.add_argument("--out", default="target/mutants", help="where the diff, mutants.out and report go")
    ap.add_argument("--in-place", action="store_true", help="mutate the source tree instead of a copy")
    ap.add_argument("--list", action="store_true", help="list the mutants and stop")
    ap.add_argument(
        "--budget-minutes",
        type=float,
        help="stop cargo-mutants after this long and report what finished",
    )
    args = ap.parse_args()

    scope = None if args.all else load_scope()
    merge_base, files, pathspec = changed_sources(args.base, scope)
    out = (ROOT / args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    summary_path = os.environ.get("GITHUB_STEP_SUMMARY")

    def emit(text: str) -> None:
        print(text)
        (out / "report.md").write_text(text)
        if summary_path:
            with open(summary_path, "a") as fh:
                fh.write(text)

    if not files:
        emit("## Mutation report\n\nNo non-test Rust source changed in the covered crates.\n")
        return 0

    packages = sorted({p for f in files if (p := package_of(f))})
    diff = out / "changes.diff"
    diff.write_text(git("diff", "-M", merge_base, "--", *pathspec))
    print(f"{len(files)} changed file(s) in {', '.join(packages)}", file=sys.stderr)

    base_cmd = mutants_cmd(packages, diff, out, args.all_tests)
    listed = run([*base_cmd, "--list"], capture_output=True)
    if listed.returncode != 0:
        print(listed.stdout + listed.stderr, file=sys.stderr)
        print("::error::cargo mutants --list failed; nothing was measured", file=sys.stderr)
        return 1
    mutants = [l for l in listed.stdout.splitlines() if l.strip()]
    if args.list:
        print("\n".join(mutants))
        return 0
    if not mutants:
        emit("## Mutation report\n\nThe changed lines hold nothing cargo-mutants can mutate.\n")
        return 0

    cmd = list(base_cmd)
    shard = None
    if len(mutants) > args.max:
        shard = f"1/{math.ceil(len(mutants) / args.max)}"
        cmd += ["--shard", shard]
    if args.in_place:
        cmd += ["--in-place"]
    print(f"running {len(mutants)} mutant(s){f', shard {shard}' if shard else ''}", file=sys.stderr)

    code, cut_short = run_with_budget(cmd, args.budget_minutes)
    finished = any(read_list(out, n) for n in ("caught.txt", "missed.txt", "timeout.txt"))
    if code not in MEASURED_EXIT_CODES and not (cut_short and finished):
        print(
            f"::error::cargo mutants exited {code}; nothing was measured "
            "(4 means the unmutated tests already fail)",
            file=sys.stderr,
        )
        return 1
    emit(report(out, packages, shard, args.all_tests, len(mutants), cut_short))
    return 0


if __name__ == "__main__":
    sys.exit(main())

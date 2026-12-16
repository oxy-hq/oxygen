#!/usr/bin/env python3
"""How far the V8 that runs Oxy Functions is behind, against the patch policy.

The policy (internal-docs/custom-app-isolate-limits.md, "V8 patch cadence"): a newer
V8 that the Rust crate we embed can take is in production within POLICY_DAYS of being
published. V8 reaches the build one way only:

    oxy-custom-apps-isolate -> deno_core -> deno_v8 (a facade) -> v8 (rusty_v8)

so a newer V8 is "available" by one of two paths, and each starts its own clock:

  lockfile  a newer `v8` release inside the major our deno_core line accepts
            (`cargo update -p v8`, no code change). Clock: that release's publish date.
  deno_core a newer `deno_core` release whose V8 requirement moves to a newer `v8`
            major (a dependency bump, sometimes with API changes in the isolate).
            Clock: that deno_core release's publish date.

A newer `v8` major that no deno_core release accepts yet is reported as upstream
exposure but starts no clock: we cannot take it without forking deno_core.

crates.io says nothing about severity, so every newer V8 starts the clock; the doc
says why that is the policy rather than a limitation of the check.

The core (parse the lockfile, compare versions, decide) is pure and unit-tested in
v8_patch_cadence.test.py. The network edge is `fetch_*` and `main`.

Exit codes: 0 within policy, 3 past it, 2 the check itself failed. Past policy is
3, not 1, because Python exits 1 on any uncaught exception: a crash must never
read as a breach.
"""

from __future__ import annotations

import argparse
import json
import sys
import time
import tomllib
import urllib.request
from dataclasses import dataclass, field
from datetime import date, datetime, timezone
from pathlib import Path

POLICY_DAYS = 14
CRATES_IO = "https://crates.io/api/v1/crates"
# crates.io asks API clients for an identifying User-Agent and at most one request a second.
USER_AGENT = "oxygen-internal-ci v8-patch-cadence"
REQUEST_GAP_SECONDS = 1.0

Version = tuple[int, int, int]


# --------------------------------------------------------------------------- versions


def parse_version(text: str) -> Version | None:
    """`150.4.0` -> (150, 4, 0). A pre-release, build tag or malformed string -> None."""
    parts = text.strip().split(".")
    if len(parts) != 3 or not all(p.isdigit() for p in parts):
        return None
    return (int(parts[0]), int(parts[1]), int(parts[2]))


def _req_base(req: str) -> tuple[str, Version | None]:
    req = req.strip()
    for op in ("^", "=", "~"):
        if req.startswith(op):
            return op, parse_version(_pad(req[1:]))
    return "^", parse_version(_pad(req))  # cargo's bare requirement is a caret


def _pad(text: str) -> str:
    parts = text.strip().split(".")
    return ".".join(parts + ["0"] * (3 - len(parts)))


def req_allows(req: str, version: Version) -> bool:
    """Cargo's `^`, `=` and `~` requirements (one comparator). Anything else -> False."""
    op, base = _req_base(req)
    if base is None:
        return False
    if op == "=":
        return version == base
    if op == "~":
        return version[:2] == base[:2] and version >= base
    # Caret: the leftmost non-zero component must match.
    if base[0] > 0:
        return version[0] == base[0] and version >= base
    if base[1] > 0:
        return version[:2] == base[:2] and version >= base
    return version == base


def req_major(req: str) -> int | None:
    _, base = _req_base(req)
    return None if base is None else base[0]


# --------------------------------------------------------------------------- lockfile


@dataclass(frozen=True)
class Pinned:
    deno_core: str
    v8: str
    deno_v8: str | None = None  # the facade, when deno_core goes through one


def _lock_packages(lock_text: str) -> dict[str, list[dict]]:
    by_name: dict[str, list[dict]] = {}
    for pkg in tomllib.loads(lock_text).get("package", []):
        by_name.setdefault(pkg["name"], []).append(pkg)
    return by_name


def _one(by_name: dict[str, list[dict]], name: str, version: str | None = None) -> dict:
    found = [p for p in by_name.get(name, []) if version is None or p["version"] == version]
    if len(found) != 1:
        have = ", ".join(p["version"] for p in by_name.get(name, [])) or "none"
        raise ValueError(f"expected one `{name}` in Cargo.lock{f' at {version}' if version else ''}, found: {have}")
    return found[0]


def _dep(pkg: dict, name: str) -> tuple[str, str | None] | None:
    """A lockfile dependency entry is `name` or `name version` (when versions are ambiguous)."""
    for entry in pkg.get("dependencies", []):
        parts = entry.split()
        if parts[0] == name:
            return name, parts[1] if len(parts) > 1 else None
    return None


def pinned_chain(lock_text: str) -> Pinned:
    """The deno_core -> (deno_v8) -> v8 chain as Cargo.lock resolves it."""
    by_name = _lock_packages(lock_text)
    core = _one(by_name, "deno_core")
    facade = _dep(core, "deno_v8")
    holder, facade_version = core, None
    if facade is not None:
        holder = _one(by_name, "deno_v8", facade[1])
        facade_version = holder["version"]
    v8_dep = _dep(holder, "v8")
    if v8_dep is None:
        raise ValueError(f"`{holder['name']}` in Cargo.lock does not depend on `v8`; is V8 still the engine?")
    v8 = _one(by_name, "v8", v8_dep[1])
    return Pinned(deno_core=core["version"], v8=v8["version"], deno_v8=facade_version)


# --------------------------------------------------------------------------- decision


@dataclass(frozen=True)
class Release:
    version: str
    published: date
    yanked: bool = False
    v8_major: int | None = None  # deno_core only: the `v8` major this release takes

    @property
    def parsed(self) -> Version | None:
        return None if self.yanked else parse_version(self.version)


@dataclass(frozen=True)
class Clock:
    path: str  # "lockfile" or "deno_core"
    first: Release  # the release that started the clock
    newest: Release  # what a bump would take today
    days_open: int
    due: date

    @property
    def overdue(self) -> bool:
        return self.days_open > POLICY_DAYS


@dataclass
class Verdict:
    pinned: Pinned
    today: date
    clocks: list[Clock] = field(default_factory=list)
    newest_v8: Release | None = None
    upstream_unreachable: Release | None = None  # oldest v8 of a major no deno_core takes yet

    @property
    def overdue(self) -> bool:
        return any(c.overdue for c in self.clocks)

    @property
    def status(self) -> str:
        if self.overdue:
            return "overdue"
        return "due" if self.clocks else "current"


def _usable(releases: list[Release]) -> list[Release]:
    return [r for r in releases if r.parsed is not None]


def _clock(path: str, newer: list[Release], today: date) -> Clock | None:
    if not newer:
        return None
    first = _earliest(newer)
    newest = max(newer, key=lambda r: r.parsed)
    days = (today - first.published).days
    return Clock(path, first, newest, days, date.fromordinal(first.published.toordinal() + POLICY_DAYS))


def _pinned_versions(pinned: Pinned) -> tuple[Version, Version]:
    v8, core = parse_version(pinned.v8), parse_version(pinned.deno_core)
    if v8 is None or core is None:
        raise ValueError(f"pinned versions are not plain releases: v8 {pinned.v8}, deno_core {pinned.deno_core}")
    return v8, core


def _moves_v8(release: Release, pinned_core: Version, pinned_major: int) -> bool:
    """A deno_core newer than ours whose chain takes a newer `v8` major."""
    if release.parsed is None or release.parsed <= pinned_core:
        return False
    return release.v8_major is not None and release.v8_major > pinned_major


def _earliest(releases: list[Release]) -> Release | None:
    return min(releases, key=lambda r: (r.published, r.parsed), default=None)


def decide(pinned: Pinned, v8_releases: list[Release], core_releases: list[Release], today: date) -> Verdict:
    pinned_v8, pinned_core = _pinned_versions(pinned)
    v8s = _usable(v8_releases)
    in_line = [r for r in v8s if r.parsed[0] == pinned_v8[0] and r.parsed > pinned_v8]
    moving = [r for r in core_releases if _moves_v8(r, pinned_core, pinned_v8[0])]
    clocks = (_clock("lockfile", in_line, today), _clock("deno_core", moving, today))
    reachable = max([pinned_v8[0]] + [r.v8_major for r in moving])
    return Verdict(
        pinned=pinned,
        today=today,
        clocks=[c for c in clocks if c],
        newest_v8=max(v8s, key=lambda r: r.parsed, default=None),
        upstream_unreachable=_earliest([r for r in v8s if r.parsed[0] > reachable]),
    )


# --------------------------------------------------------------------------- report


def _clock_line(c: Clock) -> str:
    if c.path == "lockfile":
        what = f"`v8` {c.first.version} (published {c.first.published}) is in the line deno_core accepts"
        how = f"`cargo update -p v8 --precise {c.newest.version}`"
    else:
        what = (f"`deno_core` {c.first.version} (published {c.first.published}) takes `v8` "
                f"{c.first.v8_major}.x")
        how = f"bump `deno_core` to {c.newest.version} (`v8` {c.newest.v8_major}.x)"
    state = "**PAST POLICY**" if c.overdue else "within policy"
    return f"- {what}: {c.days_open} days open, due {c.due}, {state}. Fix: {how}."


def render(v: Verdict) -> str:
    p = v.pinned
    facade = f" -> `deno_v8` {p.deno_v8}" if p.deno_v8 else ""
    lines = [
        f"## V8 patch cadence: {v.status}",
        "",
        f"Pinned: `deno_core` {p.deno_core}{facade} -> `v8` {p.v8}. "
        f"Policy: a newer V8 available through deno_core is in production within {POLICY_DAYS} days "
        "(internal-docs/custom-app-isolate-limits.md, \"V8 patch cadence\").",
        "",
    ]
    lines += [_clock_line(c) for c in v.clocks] or ["- No newer V8 is available through deno_core."]
    if v.newest_v8 is not None:
        lines.append(f"- Newest `v8` on crates.io: {v.newest_v8.version} ({v.newest_v8.published}).")
    if v.upstream_unreachable is not None:
        u = v.upstream_unreachable
        lines.append(
            f"- Upstream exposure (starts no clock): `v8` {u.version}, published {u.published} "
            f"({(v.today - u.published).days} days ago), is a major no deno_core release takes yet."
        )
    return "\n".join(lines) + "\n"


def to_json(v: Verdict) -> dict:
    return {
        "status": v.status,
        "policy_days": POLICY_DAYS,
        "pinned": {"deno_core": v.pinned.deno_core, "deno_v8": v.pinned.deno_v8, "v8": v.pinned.v8},
        "clocks": [
            {"path": c.path, "first": c.first.version, "newest": c.newest.version,
             "days_open": c.days_open, "due": c.due.isoformat(), "overdue": c.overdue}
            for c in v.clocks
        ],
        "newest_v8": v.newest_v8.version if v.newest_v8 else None,
    }


# --------------------------------------------------------------------------- network edge


def _get(path: str) -> dict:
    req = urllib.request.Request(f"{CRATES_IO}/{path}", headers={"User-Agent": USER_AGENT})
    with urllib.request.urlopen(req, timeout=30) as resp:  # noqa: S310 -- a fixed https host
        body = json.load(resp)
    time.sleep(REQUEST_GAP_SECONDS)
    return body


def fetch_releases(crate: str, floor: str) -> list[Release]:
    """Every release of `crate` down to `floor` (pages are newest-first by version)."""
    floor_v = parse_version(floor) or (0, 0, 0)
    out: list[Release] = []
    query = "?per_page=100"
    while query:
        page = _get(f"{crate}/versions{query}")
        for v in page["versions"]:
            out.append(Release(v["num"], datetime.fromisoformat(v["created_at"]).date(), v["yanked"]))
        oldest = [parse_version(v["num"]) for v in page["versions"]]
        if any(o is not None and o <= floor_v for o in oldest):
            break
        query = page["meta"].get("next_page")
    return out


def _deps(crate: str, version: str) -> dict[str, str]:
    body = _get(f"{crate}/{version}/dependencies")
    return {d["crate_id"]: d["req"] for d in body["dependencies"] if d["kind"] == "normal"}


def resolve_v8_major(core_version: str, facades: list[Release]) -> int | None:
    """The `v8` major a deno_core release takes, through the deno_v8 facade if it has one."""
    deps = _deps("deno_core", core_version)
    if "v8" in deps:
        return req_major(deps["v8"])
    if "deno_v8" not in deps:
        return None
    usable = [f for f in _usable(facades) if req_allows(deps["deno_v8"], f.parsed)]
    if not usable:
        return None
    facade = max(usable, key=lambda f: f.parsed)
    v8_req = _deps("deno_v8", facade.version).get("v8")
    return req_major(v8_req) if v8_req else None


def fetch_core_releases(pinned: Pinned) -> list[Release]:
    floor = parse_version(pinned.deno_core)
    cores = fetch_releases("deno_core", pinned.deno_core)
    facades = fetch_releases("deno_v8", "0.0.0") if pinned.deno_v8 else []
    out = []
    for r in cores:
        newer = r.parsed is not None and floor is not None and r.parsed > floor
        major = resolve_v8_major(r.version, facades) if newer else None
        out.append(Release(r.version, r.published, r.yanked, major))
    return out


# Not 1: Python exits 1 on an uncaught exception, which is not a verdict.
OVERDUE_EXIT = 3


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--lockfile", default="Cargo.lock")
    ap.add_argument("--today", help="YYYY-MM-DD; defaults to today (UTC)")
    ap.add_argument("--summary", help="write the markdown report here too")
    ap.add_argument("--json", dest="json_out", help="write the machine verdict here")
    args = ap.parse_args(argv)
    try:
        pinned = pinned_chain(Path(args.lockfile).read_text())
        v8_releases = fetch_releases("v8", pinned.v8)
        core_releases = fetch_core_releases(pinned)
        today = date.fromisoformat(args.today) if args.today else datetime.now(timezone.utc).date()
        verdict = decide(pinned, v8_releases, core_releases, today)
        report = render(verdict)
        if args.summary:
            Path(args.summary).write_text(report)
        if args.json_out:
            Path(args.json_out).write_text(json.dumps(to_json(verdict), indent=2) + "\n")
    except Exception as exc:  # every failure that is not a verdict is the check's own: 2
        print(f"::error::v8 patch cadence check failed: {type(exc).__name__}: {exc}", file=sys.stderr)
        return 2
    sys.stdout.write(report)
    return OVERDUE_EXIT if verdict.overdue else 0

if __name__ == "__main__":
    sys.exit(main())

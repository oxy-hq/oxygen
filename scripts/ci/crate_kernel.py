"""Kernel purity check for check-crate-layering.py.

A T0 (kernel) crate holds vocabulary only: types, traits, errors and pure
functions. No I/O, no clients, no runtime services. That it names no internal
crate is held by the tier check (crate_tiers.py); this module holds its
third-party dependencies to an allowlist (crate-layers.toml `[kernel]`):

- `base`, the libraries any kernel crate may take (serde, thiserror, tracing...).
- `base_features`, per base library: the only features a kernel crate may
  declare on it (tokio: `sync` and `rt`). A crate needing more takes the
  library as an exception, which lifts the limit for that crate alone.
- `exceptions`, per crate, each with its reason: the libraries the crate's job
  needs (entity is the schema, so it takes sea-orm).
- `only`, per crate, each with its reason: a narrower allowlist than `base`
  for a crate whose dependency set is itself a decision (oxy-authz, the
  authority model: domain V3-f, 2026-12-04). Its normal dependencies must be in
  it, on top of the rules above.
- `backlog`, per crate: everything else a kernel crate depends on today. It only
  shrinks. A dependency in none of the three fails the check, so a new one can't
  hide behind the backlog. A backlog entry the crate no longer uses prints a
  notice to delete it; it never fails, so two PRs that each drop one can merge
  in either order.

Dev-dependencies are exempt, as for every rule in crate-layers.toml: the graph
this receives has none. Why the rule exists: internal-docs/crate-tiers.md,
"Kernel purity".
"""

from __future__ import annotations

from typing import NamedTuple


class KernelConfig(NamedTuple):
    kernel: frozenset[str]  # the T0 crates
    base: frozenset[str]
    exceptions: dict[str, frozenset[str]]
    backlog: dict[str, frozenset[str]]
    # base library -> the features a kernel crate may declare on it
    limits: dict[str, frozenset[str]] = {}
    # crate -> the only third-party libraries it may take (`[kernel.only]`)
    only: dict[str, frozenset[str]] = {}


# A dependency declared without `default-features = false` counts as declaring
# this feature, so a limited library's default set cannot slip past its limit.
DEFAULT = "default"


class KernelConfigError(Exception):
    """The [kernel] section is malformed or contradicts itself."""


def _names(value: object, where: str) -> frozenset[str]:
    if not isinstance(value, list) or not all(isinstance(v, str) for v in value):
        raise KernelConfigError(f"{where} must be a list of crate names")
    if len(set(value)) != len(value):
        raise KernelConfigError(f"{where} lists a crate twice")
    return frozenset(value)


def _exceptions(raw: dict, kernel: frozenset[str]) -> dict[str, frozenset[str]]:
    out = {}
    for crate, entry in raw.items():
        where = f"[kernel.exceptions.{crate}]"
        if crate not in kernel:
            raise KernelConfigError(f"{where} names a crate that is not in [tiers] t0")
        if not isinstance(entry, dict) or not str(entry.get("why", "")).strip():
            raise KernelConfigError(f"{where} needs a `why`: one line of reason")
        out[crate] = _names(entry.get("crates"), f"{where} crates")
    return out


def _backlog(raw: dict, kernel: frozenset[str]) -> dict[str, frozenset[str]]:
    out = {}
    for crate, names in raw.items():
        if crate not in kernel:
            raise KernelConfigError(
                f"[kernel.backlog] names {crate!r}, which is not in [tiers] t0"
            )
        out[crate] = _names(names, f"[kernel.backlog] {crate}")
    return out


def _only(raw: dict, kernel: frozenset[str]) -> dict[str, frozenset[str]]:
    out = {}
    for crate, entry in raw.items():
        where = f"[kernel.only.{crate}]"
        if crate not in kernel:
            raise KernelConfigError(f"{where} names a crate that is not in [tiers] t0")
        if not isinstance(entry, dict) or not str(entry.get("why", "")).strip():
            raise KernelConfigError(f"{where} needs a `why`: one line of reason")
        out[crate] = _names(entry.get("crates"), f"{where} crates")
    return out


def _limits(raw: dict, base: frozenset[str]) -> dict[str, frozenset[str]]:
    out = {}
    for name, features in raw.items():
        where = f"[kernel.base_features] {name}"
        if name not in base:
            raise KernelConfigError(f"{where} limits a library that is not in base")
        out[name] = _names(features, where)
        if not out[name]:
            raise KernelConfigError(f"{where} allows no feature: drop it from base")
    return out


def _overlaps(config: KernelConfig) -> list[str]:
    """An entry listed twice is one a later cleanup would delete in one place only.
    The exception: a crate's exception may name a feature-limited base library,
    and there it lifts the limit for that crate."""
    problems = []
    for crate, names in sorted(config.exceptions.items()):
        for name in sorted((names & config.base) - config.limits.keys()):
            problems.append(f"{crate}: {name!r} is in [kernel] base and its exceptions")
    for crate, names in sorted(config.backlog.items()):
        others = config.base | config.exceptions.get(crate, frozenset())
        for name in sorted(names & others):
            problems.append(
                f"{crate}: {name!r} is in its backlog and already allowed otherwise"
            )
    return problems


def load_kernel(raw: dict) -> KernelConfig:
    """Parse `[kernel]` against `[tiers] t0` of crate-layers.toml."""
    section = raw.get("kernel")
    if not isinstance(section, dict):
        raise KernelConfigError("crate-layers.toml has no [kernel] section")
    kernel = _names(raw.get("tiers", {}).get("t0"), "[tiers] t0")
    base = _names(section.get("base"), "[kernel] base")
    config = KernelConfig(
        kernel=kernel,
        base=base,
        exceptions=_exceptions(section.get("exceptions", {}), kernel),
        backlog=_backlog(section.get("backlog", {}), kernel),
        limits=_limits(section.get("base_features", {}), base),
        only=_only(section.get("only", {}), kernel),
    )
    problems = _overlaps(config)
    if problems:
        raise KernelConfigError("; ".join(problems))
    return config


Features = dict[str, dict[str, frozenset[str]]]


def _over_limit(
    config: KernelConfig, crate: str, third_party: frozenset[str], features: Features
) -> list[str]:
    """A feature-limited base library declared with a feature outside its limit."""
    failures = []
    exceptions = config.exceptions.get(crate, frozenset())
    for name in sorted((third_party & config.limits.keys()) - exceptions):
        allowed = config.limits[name]
        declared = features.get(crate, {}).get(name, frozenset())
        extra = sorted(declared - allowed)
        if extra:
            failures.append(
                f"{crate} -> {name} features {extra}: a kernel crate may declare "
                f"{name!r} with {sorted(allowed)} only (`default-features = false`; "
                "a workspace-inherited entry inherits its features). Declare those, "
                "or move the code that needs more up a tier."
            )
    return failures


def check_kernel(
    config: KernelConfig, graph: dict[str, frozenset[str]], features: Features
) -> tuple[list[str], list[str]]:
    """(failures, notices). `graph` maps each workspace member to its normal and
    build dependencies; a dependency that is not a member is third-party.
    `features` maps a member to the features each of those dependencies is
    declared with (DEFAULT included unless `default-features = false`): what the
    manifest asks for, not what feature unification compiles."""
    members = frozenset(graph)
    failures, notices = [], []
    for crate in sorted(config.kernel & members):
        third_party = graph[crate] - members
        exceptions = config.exceptions.get(crate, frozenset())
        backlog = config.backlog.get(crate, frozenset())
        for name in sorted(third_party - config.base - exceptions - backlog):
            failures.append(
                f"{crate} -> {name}: a kernel (T0) crate holds vocabulary only, and "
                f"{name!r} is not in [kernel] base or this crate's exceptions. Move "
                "the code that needs it up a tier; never add it to the backlog."
            )
        if crate in config.only:
            for name in sorted(third_party - config.only[crate]):
                failures.append(
                    f"{crate} -> {name}: [kernel.only.{crate}] allows "
                    f"{sorted(config.only[crate])} and nothing else. That set is a "
                    "decision, not a default: change it with the person who made it."
                )
        failures += _over_limit(config, crate, third_party, features)
        for name in sorted(backlog - third_party):
            notices.append(
                f"{crate} no longer depends on {name!r}: delete it from "
                f"[kernel.backlog] {crate}."
            )
    return failures, notices


# --- self-test -------------------------------------------------------------


def _raw(**kernel: object) -> dict:
    return {"tiers": {"t0": ["k", "schema"]}, "kernel": {"base": ["serde"], **kernel}}


def _limited(**kernel: object) -> dict:
    """A config with tokio in base, limited to `sync` and `rt`."""
    raw = _raw(**kernel)
    raw["kernel"]["base"] = ["serde", "tokio"]
    raw["kernel"]["base_features"] = {"tokio": ["sync", "rt"]}
    return raw


_SHIPPED = {
    "exceptions": {"schema": {"crates": ["sea-orm"], "why": "it is the schema"}},
    "backlog": {"k": ["reqwest", "tokio"]},
}


def _expect_error(raw: dict, expect: str) -> None:
    try:
        load_kernel(raw)
    except KernelConfigError as error:
        assert expect in str(error), (expect, str(error))
    else:  # pragma: no cover
        raise AssertionError(f"expected a config error containing {expect!r}")


def _self_test_check() -> int:
    config = load_kernel(_raw(**_SHIPPED))
    graph = {
        "k": frozenset({"serde", "reqwest", "tokio", "schema"}),
        "schema": frozenset({"serde", "sea-orm"}),
        "upper": frozenset({"k", "axum"}),  # not a kernel crate: anything goes
    }
    assert check_kernel(config, graph, {}) == ([], []), check_kernel(config, graph, {})

    # A new third-party dependency on a kernel crate fails, backlog or not.
    failures, _ = check_kernel(config, {**graph, "k": graph["k"] | {"sentry"}}, {})
    assert len(failures) == 1 and "k -> sentry" in failures[0], failures

    # An exception is the crate's own: another kernel crate can't use it.
    failures, _ = check_kernel(config, {**graph, "k": graph["k"] | {"sea-orm"}}, {})
    assert len(failures) == 1 and "k -> sea-orm" in failures[0], failures

    # A backlog entry no longer used is a notice to shrink it, never a failure.
    only = {**graph, "k": frozenset({"reqwest"})}
    failures, notices = check_kernel(config, only, {})
    assert not failures and len(notices) == 1 and "'tokio'" in notices[0], notices

    # Internal (member) dependencies are the tier check's business, not this one's.
    assert check_kernel(config, {**graph, "k": frozenset({"upper"})}, {})[0] == []
    return 5 + _self_test_limits() + _self_test_only()


def _self_test_only() -> int:
    """A crate narrowed below base: within its set, and a base library outside it."""
    raw = _raw(only={"k": {"crates": ["uuid"], "why": "it is the model"}})
    raw["kernel"]["base"] = ["serde", "uuid"]
    config = load_kernel(raw)
    graph = {"k": frozenset({"uuid"}), "schema": frozenset({"serde"})}
    assert check_kernel(config, graph, {}) == ([], [])

    # A base library is still refused to the narrowed crate, and to it alone.
    failures, _ = check_kernel(config, {**graph, "k": frozenset({"uuid", "serde"})}, {})
    assert len(failures) == 1 and "k -> serde" in failures[0], failures
    assert "[kernel.only.k]" in failures[0], failures

    # Narrowing never widens: a library in `only` but not in base still fails.
    raw = _raw(only={"k": {"crates": ["reqwest"], "why": "y"}})
    failures, _ = check_kernel(load_kernel(raw), {"k": frozenset({"reqwest"})}, {})
    assert len(failures) == 1 and "not in [kernel] base" in failures[0], failures
    return 3


def _self_test_limits() -> int:
    """A feature-limited base library: within the limit, over it, and lifted."""
    config = load_kernel(_limited(
        exceptions={"schema": {"crates": ["tokio"], "why": "it is the runtime"}}
    ))
    graph = {"k": frozenset({"serde", "tokio"}), "schema": frozenset({"tokio"})}

    def features(k: set[str], schema: set[str] | None = None) -> Features:
        return {"k": {"tokio": frozenset(k)},
                "schema": {"tokio": frozenset(schema or {"full"})}}

    # Within the limit passes; so does a subset of it.
    assert check_kernel(config, graph, features({"sync", "rt"})) == ([], [])
    assert check_kernel(config, graph, features({"sync"})) == ([], [])

    # One feature over fails, naming it. Matching is exact: rt-multi-thread is
    # not rt, and `full` (what the workspace entry carries) is not allowed.
    for over in ("full", "rt-multi-thread", "net"):
        failures, _ = check_kernel(config, graph, features({"sync", over}))
        assert len(failures) == 1 and f"k -> tokio features ['{over}']" in failures[0], (
            over, failures)

    # Default features count unless switched off, so they can't bypass the limit.
    failures, _ = check_kernel(config, graph, features({"rt", DEFAULT}))
    assert len(failures) == 1 and "'default'" in failures[0], failures

    # The crate's own exception lifts the limit for it alone (schema takes full).
    assert check_kernel(config, graph, features({"rt"}, {"full", DEFAULT}))[0] == []

    # Only declared features are read: a dependency absent from `features`
    # (no entry) declares none.
    assert check_kernel(config, graph, {})[0] == []
    return 7


def _self_test_config() -> int:
    _expect_error({"tiers": {"t0": ["k"]}}, "no [kernel] section")
    _expect_error(_raw(exceptions={"schema": {"crates": ["sea-orm"]}}), "needs a `why`")
    _expect_error(_raw(exceptions={"gone": {"crates": ["x"], "why": "y"}}),
                  "not in [tiers] t0")
    _expect_error(_raw(backlog={"gone": ["x"]}), "not in [tiers] t0")
    _expect_error(_raw(backlog={"k": ["serde"]}), "already allowed otherwise")
    _expect_error(_raw(exceptions={"k": {"crates": ["serde"], "why": "y"}}),
                  "base and its exceptions")
    _expect_error(_raw(backlog={"k": ["x", "x"]}), "twice")
    _expect_error(_raw(only={"gone": {"crates": ["x"], "why": "y"}}), "not in [tiers] t0")
    _expect_error(_raw(only={"k": {"crates": ["serde"]}}), "needs a `why`")
    # A limit names a base library, and allows something.
    _expect_error(_raw(base_features={"tokio": ["rt"]}), "not in base")
    limited = _limited()
    limited["kernel"]["base_features"] = {"tokio": []}
    _expect_error(limited, "allows no feature")
    # A limited library in the backlog is still listed twice; an exception
    # naming it is not (it lifts the limit), but one naming plain base is.
    _expect_error(_limited(backlog={"k": ["tokio"]}), "already allowed otherwise")
    load_kernel(_limited(exceptions={"k": {"crates": ["tokio"], "why": "y"}}))
    _expect_error(_limited(exceptions={"k": {"crates": ["serde"], "why": "y"}}),
                  "base and its exceptions")
    return 14


def self_test() -> int:
    """Synthetic configs and graphs: each way the kernel check can pass or fail."""
    return _self_test_check() + _self_test_config()

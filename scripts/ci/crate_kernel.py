"""Kernel purity check for check-crate-layering.py.

A T0 (kernel) crate holds vocabulary only: types, traits, errors and pure
functions. No I/O, no clients, no runtime services. That it names no internal
crate is held by the tier check (crate_tiers.py); this module holds its
third-party dependencies to an allowlist (crate-layers.toml `[kernel]`):

- `base`, the libraries any kernel crate may take (serde, thiserror, tracing...).
- `exceptions`, per crate, each with its reason: the libraries the crate's job
  needs (entity is the schema, so it takes sea-orm).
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


def _overlaps(config: KernelConfig) -> list[str]:
    """An entry listed twice is one a later cleanup would delete in one place only."""
    problems = []
    for crate, names in sorted(config.exceptions.items()):
        for name in sorted(names & config.base):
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
    config = KernelConfig(
        kernel=kernel,
        base=_names(section.get("base"), "[kernel] base"),
        exceptions=_exceptions(section.get("exceptions", {}), kernel),
        backlog=_backlog(section.get("backlog", {}), kernel),
    )
    problems = _overlaps(config)
    if problems:
        raise KernelConfigError("; ".join(problems))
    return config


def check_kernel(
    config: KernelConfig, graph: dict[str, frozenset[str]]
) -> tuple[list[str], list[str]]:
    """(failures, notices). `graph` maps each workspace member to its normal and
    build dependencies; a dependency that is not a member is third-party."""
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
        for name in sorted(backlog - third_party):
            notices.append(
                f"{crate} no longer depends on {name!r}: delete it from "
                f"[kernel.backlog] {crate}."
            )
    return failures, notices


# --- self-test -------------------------------------------------------------


def _raw(**kernel: object) -> dict:
    return {"tiers": {"t0": ["k", "schema"]}, "kernel": {"base": ["serde"], **kernel}}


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
    assert check_kernel(config, graph) == ([], []), check_kernel(config, graph)

    # A new third-party dependency on a kernel crate fails, backlog or not.
    failures, _ = check_kernel(config, {**graph, "k": graph["k"] | {"sentry"}})
    assert len(failures) == 1 and "k -> sentry" in failures[0], failures

    # An exception is the crate's own: another kernel crate can't use it.
    failures, _ = check_kernel(config, {**graph, "k": graph["k"] | {"sea-orm"}})
    assert len(failures) == 1 and "k -> sea-orm" in failures[0], failures

    # A backlog entry no longer used is a notice to shrink it, never a failure.
    failures, notices = check_kernel(config, {**graph, "k": frozenset({"reqwest"})})
    assert not failures and len(notices) == 1 and "'tokio'" in notices[0], notices

    # Internal (member) dependencies are the tier check's business, not this one's.
    assert check_kernel(config, {**graph, "k": frozenset({"upper"})})[0] == []
    return 5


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
    return 7


def self_test() -> int:
    """Synthetic configs and graphs: each way the kernel check can pass or fail."""
    return _self_test_check() + _self_test_config()

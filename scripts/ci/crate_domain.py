"""Domain-to-infra backlog for check-crate-layering.py.

The domain phase moves the workspace to the onion tiers, where a domain and an
infrastructure crate sit side by side and neither may depend on the other. A
domain that needs infrastructure owns a port (in the domain or the kernel), and
an adapter above both implements it. In today's tiers that dependency is legal:
a T2 domain may depend on T1. So every T2 -> T1 dependency is a debt to be paid
before the tier map flips.

`[domain_edges] allowed` in crate-layers.toml names each one. It only shrinks:

- A T2 -> T1 dependency that is not listed fails. A new one cannot hide behind
  the count, and one removed cannot be swapped for another.
- A listed one that is no longer a T2 -> T1 dependency fails too, until its line
  is deleted: the PR that removed the dependency, or re-tiered one of its ends,
  deletes the line. Two PRs removing different dependencies delete different
  lines, so they never conflict.

Dev-dependencies are exempt, as for every rule in crate-layers.toml: the graph
this receives has none. Which tiers it compares is in the toml (`from`, `to`),
so the flip edits data, not this file. Why: internal-docs/crate-tiers.md.
"""

from __future__ import annotations

from typing import NamedTuple

import crate_tiers

ARROW = crate_tiers.ARROW
SECTION = "[domain_edges]"


class DomainConfig(NamedTuple):
    from_tier: int  # index into crate_tiers.TIER_NAMES
    to_tier: int
    allowed: frozenset[tuple[str, str]]


class DomainConfigError(Exception):
    """The [domain_edges] section is malformed."""


def _tier_index(section: dict, key: str) -> int:
    name = section.get(key)
    if name not in crate_tiers.TIER_NAMES:
        raise DomainConfigError(
            f"{SECTION} {key} must be one of {', '.join(crate_tiers.TIER_NAMES)}"
        )
    return crate_tiers.TIER_NAMES.index(name)


def _parse_edge(entry: object) -> tuple[str, str]:
    parts = [part.strip() for part in str(entry).split(ARROW)]
    if not isinstance(entry, str) or len(parts) != 2 or not all(parts):
        raise DomainConfigError(f"{SECTION} allowed: {entry!r} is not 'crate -> crate'")
    return parts[0], parts[1]


def load_domain(raw: dict) -> DomainConfig:
    """Parse `[domain_edges]` from parsed crate-layers.toml."""
    section = raw.get("domain_edges")
    if not isinstance(section, dict):
        raise DomainConfigError(f"crate-layers.toml has no {SECTION} section")
    allowed = [_parse_edge(entry) for entry in section.get("allowed", [])]
    if len(set(allowed)) != len(allowed):
        raise DomainConfigError(f"{SECTION} allowed lists a dependency twice")
    return DomainConfig(
        from_tier=_tier_index(section, "from"),
        to_tier=_tier_index(section, "to"),
        allowed=frozenset(allowed),
    )


def domain_edges(
    config: DomainConfig, tier_of: dict[str, int], internal: dict[str, frozenset[str]]
) -> frozenset[tuple[str, str]]:
    """Every dependency from the `from` tier to the `to` tier.

    `.get`, not indexing: an unplaced crate is the tier check's failure to
    report, and a KeyError here would bury it.
    """
    return frozenset(
        (source, target)
        for source, targets in internal.items()
        if tier_of.get(source) == config.from_tier
        for target in targets
        if tier_of.get(target) == config.to_tier
    )


def check_domain(
    config: DomainConfig, tier_of: dict[str, int], internal: dict[str, frozenset[str]]
) -> tuple[list[str], int]:
    """(failures, backlog size). `internal` is crate_tiers.internal_graph's."""
    found = domain_edges(config, tier_of, internal)
    low, high = f"T{config.to_tier}", f"T{config.from_tier}"
    failures = [
        f"{a}{ARROW}{b}: a new {high} -> {low} dependency (domain -> infra). Invert "
        f"it: a port in the domain or the kernel, implemented by an adapter above "
        f"both; never add it to {SECTION} allowed."
        for a, b in sorted(found - config.allowed)
    ]
    failures += [
        f"{a}{ARROW}{b} is listed in {SECTION} allowed but is no longer a {high} -> "
        f"{low} dependency. Good — delete its line in crate-layers.toml in this PR."
        for a, b in sorted(config.allowed - found)
    ]
    return failures, len(found)


# --- self-test -------------------------------------------------------------

_TIER_OF = {"server": 4, "api": 3, "domain": 2, "other": 2, "infra": 1, "db": 1,
            "kernel": 0}
_INTERNAL = {
    "server": frozenset({"api", "infra"}),
    "api": frozenset({"domain", "infra"}),
    "domain": frozenset({"infra", "kernel"}),
    "other": frozenset({"db"}),
    "infra": frozenset({"kernel"}),
    "db": frozenset(),
    "kernel": frozenset(),
}
_BACKLOG = frozenset({("domain", "infra"), ("other", "db")})


def _config(allowed: frozenset[tuple[str, str]] = _BACKLOG) -> DomainConfig:
    return DomainConfig(from_tier=2, to_tier=1, allowed=allowed)


def self_test() -> int:
    """Synthetic graphs: each way the backlog can pass or fail."""
    return _self_test_check() + _self_test_swap() + _self_test_config()


def _self_test_check() -> int:
    passed = 0
    # Clean: only T2 -> T1 counts; T3 -> T1 and T4 -> T1 are not domain debt.
    assert check_domain(_config(), _TIER_OF, _INTERNAL) == ([], 2)
    passed += 1
    # A new T2 -> T1 dependency fails, by name, however short the list is.
    grown = dict(_INTERNAL, other=frozenset({"db", "infra"}))
    failures, count = check_domain(_config(), _TIER_OF, grown)
    assert count == 3 and len(failures) == 1, (failures, count)
    assert failures[0].startswith("other -> infra: a new T2 -> T1"), failures
    passed += 1
    # A listed one that is gone fails until its line is deleted.
    shrunk = dict(_INTERNAL, other=frozenset())
    failures, count = check_domain(_config(), _TIER_OF, shrunk)
    assert count == 1 and len(failures) == 1, (failures, count)
    assert "other -> db is listed" in failures[0], failures
    assert "delete its line" in failures[0], failures
    passed += 1
    # Re-tiering an end also clears a line: it must be deleted, not left behind.
    retiered = dict(_TIER_OF, db=0)
    failures, _ = check_domain(_config(), retiered, _INTERNAL)
    assert len(failures) == 1 and "no longer a T2 -> T1" in failures[0], failures
    passed += 1
    # An unplaced crate is the tier check's to report; this one must not crash.
    unplaced = dict(_INTERNAL, new=frozenset({"infra"}))
    assert check_domain(_config(), _TIER_OF, unplaced) == ([], 2)
    passed += 1
    return passed


def _self_test_swap() -> int:
    # Removing one dependency and adding another keeps the count and still fails,
    # both ways: the new one and the stale line.
    swapped = dict(_INTERNAL, other=frozenset({"infra"}))
    failures, count = check_domain(_config(), _TIER_OF, swapped)
    assert count == 2 and len(failures) == 2, (failures, count)
    assert failures[0].startswith("other -> infra: a new"), failures
    assert failures[1].startswith("other -> db is listed"), failures
    return 1


def _expect_error(raw: dict, expect: str) -> None:
    try:
        load_domain(raw)
    except DomainConfigError as error:
        assert expect in str(error), (expect, str(error))
    else:  # pragma: no cover
        raise AssertionError(f"{raw} must raise {expect!r}")


def _self_test_config() -> int:
    passed = 0
    base = {"from": "t2", "to": "t1"}
    loaded = load_domain({"domain_edges": dict(base, allowed=["a -> b"])})
    assert loaded == DomainConfig(2, 1, frozenset({("a", "b")})), loaded
    passed += 1
    for raw, expect in (
        ({}, "no [domain_edges] section"),
        ({"domain_edges": dict(base, allowed=["a->"])}, "is not 'crate -> crate'"),
        ({"domain_edges": dict(base, allowed=["a -> b -> c"])},
         "is not 'crate -> crate'"),
        ({"domain_edges": dict(base, allowed=[3])}, "is not 'crate -> crate'"),
        ({"domain_edges": dict(base, allowed=["a -> b", "a ->  b"])},
         "lists a dependency twice"),
        ({"domain_edges": {"from": "t9", "to": "t1"}}, "from must be one of"),
        ({"domain_edges": {"from": "t2"}}, "to must be one of"),
    ):
        _expect_error(raw, expect)
        passed += 1
    return passed

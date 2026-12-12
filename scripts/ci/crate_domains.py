"""Same-domain check for check-crate-layering.py.

`crate-layers.toml` `[domains]` maps each crate to a bounded context, and a
surface or adapter (T2) may depend on a domain core (a `[layers]` `domain_cores`
crate, T1) of its own domain only. backend-architecture.md ("Where a crate
lives") states the rule: an adapter names its own domain's core and nothing in
another domain, and reaches another domain through that domain's driver port or
a queued task.

For each normal or build dependency `a -> b` where `a` is a T2 crate and `b` is
a domain core, the edge is allowed when:

- `a` is in `[domains.exempt]` (composition and the root, which wire domains), or
- `b` is in `[domains.exempt]` (a core no domain owns, such as the generated route
  table), or
- `b` is in `[domains.shared]` `cores` (the sanctioned entry points any surface
  may name), or
- `a` and `b` are in the same domain.

Any other edge must be listed in `[domains.backlog]` `allowed`, one
`"<surface> -> <core>"` per line. The list only shrinks, like `[tier_edges]`:
an unlisted edge fails, and a listed one that is gone fails until its line is
deleted, in the PR that removed the edge. Dev-dependencies are not in the graph
(check-crate-layering.py drops them), so they are exempt, as in every other rule.

The map is checked against the workspace: every T1 domain core must be in a
domain, in `shared` or in `exempt`, and every T2 crate must be in a domain or in
`exempt`, so a new crate cannot sit outside the check. The map is plain data (a
crate is in at most one domain), so other checks can read it with `load_domains`.
"""

from __future__ import annotations

from typing import NamedTuple

ARROW = " -> "
# `[tiers]` level of the adapters: crates/api-*, driven adapters, composition.
ADAPTER_TIER = 2
# Keys under `[domains]` that are tables, not domains.
_TABLES = ("shared", "exempt", "backlog")


class DomainConfig(NamedTuple):
    domain_of: dict[str, str]
    shared: frozenset[str]
    exempt: frozenset[str]
    allowed: frozenset[tuple[str, str]]
    domain_cores: frozenset[str]


class DomainConfigError(Exception):
    """The domain map or the backlog is inconsistent."""


def _parse_edge(entry: str) -> tuple[str, str]:
    parts = [part.strip() for part in entry.split(ARROW)]
    if len(parts) != 2 or not all(parts):
        raise DomainConfigError(f"[domains.backlog] allowed: {entry!r} is not 'crate -> crate'")
    return parts[0], parts[1]


def _domain_members(domains: dict) -> dict[str, str]:
    """crate -> domain, from the list-valued keys of `[domains]`."""
    domain_of: dict[str, str] = {}
    for name, members in domains.items():
        if name in _TABLES:
            continue
        if not isinstance(members, list):
            raise DomainConfigError(f"[domains] {name!r} must be a list of crates")
        for crate in members:
            if crate in domain_of:
                raise DomainConfigError(
                    f"{crate!r} is in two domains ({domain_of[crate]!r}, {name!r})"
                )
            domain_of[crate] = name
    return domain_of


def load_domains(raw: dict) -> DomainConfig:
    """Read `[domains]` (and its tables) and `[layers] domain_cores`."""
    domains = raw.get("domains")
    cores = (raw.get("layers") or {}).get("domain_cores")
    if domains is None or cores is None:
        raise DomainConfigError("crate-layers.toml needs [domains] and [layers] domain_cores")
    domain_of = _domain_members(domains)
    shared = frozenset((domains.get("shared") or {}).get("cores", []))
    exempt = frozenset((domains.get("exempt") or {}).get("crates", []))
    both = sorted(exempt & domain_of.keys())
    if both:
        raise DomainConfigError(f"{', '.join(both)} is in a domain and in [domains.exempt]")
    allowed = [_parse_edge(e) for e in (domains.get("backlog") or {}).get("allowed", [])]
    if len(set(allowed)) != len(allowed):
        raise DomainConfigError("[domains.backlog] allowed lists an edge twice")
    return DomainConfig(domain_of, shared, exempt, frozenset(allowed), frozenset(cores))


def mapping_problems(
    config: DomainConfig, tier_of: dict[str, int], graph: dict[str, frozenset[str]]
) -> list[str]:
    """Problems with the map itself: unmapped crates and stale entries."""
    members = frozenset(graph)
    problems = [
        f"{crate!r} is a domain core in no domain: add it to a domain, "
        f"[domains.shared] or [domains.exempt] in crate-layers.toml"
        for crate in sorted(config.domain_cores & members)
        if crate not in config.domain_of
        and crate not in config.shared
        and crate not in config.exempt
    ]
    problems += [
        f"{crate!r} is a T{ADAPTER_TIER} crate in no domain: add it to a domain or "
        f"[domains.exempt] in crate-layers.toml"
        for crate in sorted(members)
        if tier_of.get(crate) == ADAPTER_TIER
        and crate not in config.domain_of
        and crate not in config.exempt
    ]
    problems += [
        f"[domains] lists {crate!r}, which is not a workspace member"
        for crate in sorted((config.domain_of.keys() | config.exempt | config.shared) - members)
    ]
    problems += [
        f"[domains.shared] lists {crate!r}, which is not a domain core"
        for crate in sorted(config.shared - config.domain_cores)
    ]
    return problems


# The custom-apps domain's crates must keep this in their lib name: the Sentry
# filter (crates/infrastructure/telemetry/src/sentry_filter.rs) drops events from any module path
# containing it, so customer data stays out of Sentry. A member without it fails
# open: its events reach Sentry.
SENTRY_MARKER_DOMAIN = "custom-apps"
SENTRY_MARKER = "custom_apps"


def lib_names(metadata: dict) -> dict[str, str]:
    """package -> the name its library is imported by (`[lib] name`, else the
    package name with `-` as `_`), as `cargo metadata` reports it."""
    names = {}
    for package in metadata.get("packages") or []:
        libs = [
            target["name"]
            for target in package.get("targets", [])
            if {"lib", "rlib", "dylib", "cdylib", "staticlib", "proc-macro"}
            & set(target.get("kind", []))
        ]
        names[package["name"]] = libs[0] if libs else package["name"].replace("-", "_")
    return names


def sentry_marker_problems(config: DomainConfig, libs: dict[str, str]) -> list[str]:
    """Members of the custom-apps domain whose lib name lacks the Sentry marker."""
    return [
        f"{crate!r} is in the {SENTRY_MARKER_DOMAIN!r} domain but its lib name "
        f"{libs.get(crate, crate.replace('-', '_'))!r} lacks {SENTRY_MARKER!r}, so the "
        f"Sentry data-plane filter would let its events through (fail open). Name the "
        f"crate with {SENTRY_MARKER.replace('_', '-')!r} in it, or, if it logs nothing "
        f"customer-derived, say so in the filter instead."
        for crate in sorted(config.domain_of)
        if config.domain_of[crate] == SENTRY_MARKER_DOMAIN
        and SENTRY_MARKER not in libs.get(crate, crate.replace("-", "_"))
    ]


def domain_edges(
    config: DomainConfig, tier_of: dict[str, int], graph: dict[str, frozenset[str]]
) -> list[tuple[str, str]]:
    """Every T2 -> domain-core dependency that crosses a domain and is not exempt
    or shared: the edges that must be in the backlog."""
    return sorted(
        (source, target)
        for source, targets in graph.items()
        if tier_of.get(source) == ADAPTER_TIER and source not in config.exempt
        for target in targets
        if target in config.domain_cores
        and target not in config.shared
        and target not in config.exempt
        and config.domain_of.get(source) != config.domain_of.get(target)
    )


def edge_failures(config: DomainConfig, found: list[tuple[str, str]]) -> list[str]:
    """New cross-domain dependencies, and backlog entries that no longer exist."""
    seen = frozenset(found)
    domain = config.domain_of
    failures = [
        f"{a}{ARROW}{b}: {a} is in domain {domain.get(a)!r} and {b} in "
        f"{domain.get(b)!r}. An adapter names its own domain's core only: call the "
        f"other domain through its driver port or a queued task, or move the code; "
        f"never add it to [domains.backlog] allowed."
        for a, b in sorted(seen - config.allowed)
    ]
    failures += [
        f"{a}{ARROW}{b} is listed in [domains.backlog] allowed but is no longer a "
        f"cross-domain dependency. Good: delete its line in crate-layers.toml in this PR."
        for a, b in sorted(config.allowed - seen)
    ]
    return failures


def check_domains(
    config: DomainConfig, tier_of: dict[str, int], graph: dict[str, frozenset[str]]
) -> tuple[list[str], int]:
    """(failures, number of backlog edges found) for the whole domain check."""
    problems = mapping_problems(config, tier_of, graph)
    if problems:
        return problems, 0
    found = domain_edges(config, tier_of, graph)
    return edge_failures(config, found), len(found)


# --- self-test -------------------------------------------------------------


def _config(**changes) -> DomainConfig:
    base = dict(
        domain_of={
            "core-a": "a", "api-a": "a", "core-b": "b", "api-b": "b", "core-s": "s",
        },
        shared=frozenset({"core-s"}),
        exempt=frozenset({"composer"}),
        allowed=frozenset(),
        domain_cores=frozenset({"core-a", "core-b", "core-s"}),
    )
    base.update(changes)
    return DomainConfig(**base)


_TIERS = {
    "core-a": 1, "core-b": 1, "core-s": 1,
    "api-a": 2, "api-b": 2, "composer": 2, "server": 3,
}


def _graph(**edges: set[str]) -> dict[str, frozenset[str]]:
    graph = {crate: frozenset() for crate in _TIERS}
    graph.update({crate: frozenset(targets) for crate, targets in edges.items()})
    return graph


def _run(config: DomainConfig, graph: dict[str, frozenset[str]]):
    return check_domains(config, _TIERS, graph)


def self_test() -> int:
    return (
        _self_test_edges() + _self_test_mapping() + _self_test_dev_deps()
        + _self_test_config() + _self_test_sentry_marker()
    )


def _self_test_sentry_marker() -> int:
    config = _config(domain_of={
        "oxy-custom-apps": "custom-apps", "oxy-api-custom-apps-x": "custom-apps",
        "oxy-api-other": "other",
    })
    libs = {"oxy-custom-apps": "oxy_custom_apps", "oxy-api-custom-apps-x": "oxy_api_custom_apps_x"}
    assert sentry_marker_problems(config, libs) == []
    # A member renamed without the marker fails; a crate of another domain is not judged.
    bad = dict(libs, **{"oxy-api-custom-apps-x": "oxy_api_ca_x"})
    problems = sentry_marker_problems(config, bad)
    assert len(problems) == 1 and "'oxy-api-custom-apps-x'" in problems[0], problems
    # A `[lib] name` override counts, not the package name.
    problems = sentry_marker_problems(config, dict(libs, **{"oxy-custom-apps": "oxy_ca"}))
    assert len(problems) == 1 and "'oxy-custom-apps'" in problems[0], problems
    # lib_names reads the lib target, else falls back to the package name.
    metadata = {"packages": [
        {"name": "a-b", "targets": [{"kind": ["lib"], "name": "renamed"}]},
        {"name": "c-d", "targets": [{"kind": ["bin"], "name": "c-d"}]},
    ]}
    assert lib_names(metadata) == {"a-b": "renamed", "c-d": "c_d"}
    return 4


def _self_test_edges() -> int:
    # Same domain, a shared core and an exempt source are all allowed.
    failures, count = _run(_config(), _graph(**{"api-a": {"core-a", "core-s"}}))
    assert failures == [] and count == 0, failures
    failures, count = _run(_config(), _graph(composer={"core-a", "core-b"}))
    assert failures == [] and count == 0, failures

    # A cross-domain edge that is not listed fails.
    failures, _ = _run(_config(), _graph(**{"api-a": {"core-b"}}))
    assert len(failures) == 1 and "api-a -> core-b" in failures[0], failures

    # Listed, it passes and is counted; once the edge is gone, the line fails.
    listed = _config(allowed=frozenset({("api-a", "core-b")}))
    failures, count = _run(listed, _graph(**{"api-a": {"core-b"}}))
    assert failures == [] and count == 1, failures
    failures, _ = _run(listed, _graph())
    assert len(failures) == 1 and "no longer a cross-domain" in failures[0], failures

    # An exempt core has no domain and is named by anyone.
    failures, _ = _run(_config(exempt=frozenset({"composer", "core-b"}),
                               domain_of={"core-a": "a", "api-a": "a", "api-b": "b", "core-s": "s"}),
                       _graph(**{"api-a": {"core-b"}}))
    assert failures == [], failures

    # An edge to an infrastructure (non-core) crate is out of scope, and so is a
    # T1 source: only T2 -> domain core is judged.
    graph = _graph(**{"api-a": {"infra"}, "core-a": {"core-b"}})
    graph["infra"] = frozenset()
    failures, _ = check_domains(_config(), dict(_TIERS, infra=1), graph)
    assert failures == [], failures
    return 8


def _self_test_mapping() -> int:
    # An unmapped T2 crate and an unmapped domain core both fail.
    config = _config(domain_of={"core-a": "a", "core-b": "b", "core-s": "s", "api-a": "a"})
    failures, _ = _run(config, _graph())
    assert len(failures) == 1 and "'api-b' is a T2 crate in no domain" in failures[0], failures
    config = _config(domain_of={"core-a": "a", "api-a": "a", "api-b": "b", "core-s": "s"})
    failures, _ = _run(config, _graph())
    assert len(failures) == 1 and "'core-b' is a domain core in no domain" in failures[0], failures

    # A stale entry and a shared crate that is not a core fail.
    failures, _ = _run(_config(exempt=frozenset({"composer", "gone"})), _graph())
    assert any("'gone', which is not a workspace member" in f for f in failures), failures
    failures, _ = _run(_config(shared=frozenset({"core-s", "api-a"})), _graph())
    assert any("'api-a', which is not a domain core" in f for f in failures), failures
    return 4


def _self_test_dev_deps() -> int:
    # Dev-dependencies never reach this check: check-crate-layering.py builds the
    # graph from normal and build dependencies only, so a cross-domain
    # dev-dependency leaves no edge here.
    import importlib.util
    from pathlib import Path

    spec = importlib.util.spec_from_file_location(
        "check_crate_layering", Path(__file__).with_name("check-crate-layering.py")
    )
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    metadata = {"packages": [{"name": "api-a", "dependencies": [
        {"name": "core-b", "kind": "dev"}, {"name": "core-a", "kind": None},
    ]}]}
    graph = module.graph_from_metadata(metadata)
    assert graph["api-a"] == frozenset({"core-a"}), graph
    failures, _ = _run(_config(), dict(_graph(), **graph))
    assert failures == [], failures
    return 1


def _expect_error(raw: dict, expect: str) -> None:
    try:
        load_domains(raw)
    except DomainConfigError as error:
        assert expect in str(error), (expect, str(error))
    else:  # pragma: no cover
        raise AssertionError(f"{raw} must raise {expect!r}")


def _self_test_config() -> int:
    layers = {"domain_cores": ["core-a"]}
    parsed = load_domains({
        "layers": layers,
        "domains": {
            "a": ["core-a", "api-a"],
            "shared": {"cores": ["core-a"]},
            "exempt": {"crates": ["composer"]},
            "backlog": {"allowed": ["api-a -> core-b"]},
        },
    })
    assert parsed.domain_of == {"core-a": "a", "api-a": "a"}
    assert parsed.allowed == {("api-a", "core-b")} and parsed.exempt == {"composer"}
    passed = 1
    for domains, expect in (
        ({"a": ["x"], "b": ["x"]}, "is in two domains"),
        ({"a": ["x"], "exempt": {"crates": ["x"]}}, "in a domain and in [domains.exempt]"),
        ({"a": "x"}, "must be a list"),
        ({"backlog": {"allowed": ["x"]}}, "is not 'crate -> crate'"),
        ({"backlog": {"allowed": ["x -> y", "x -> y"]}}, "lists an edge twice"),
    ):
        _expect_error({"layers": layers, "domains": domains}, expect)
        passed += 1
    _expect_error({"layers": layers}, "needs [domains]")
    return passed + 1

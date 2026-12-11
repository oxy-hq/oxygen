#!/usr/bin/env python3
"""Fail if a crate depends across a layer boundary it may not cross.

It also holds the whole workspace to the four-tier rule (crate_tiers.py): the
longest internal dependency chain may only get shorter, the longest chain with
no agentic crate in it may only get shorter under its own cap, and every
dependency that breaks the tiers must be named in the config's allowed list,
which only shrinks. And it holds the kernel (T0) crates to vocabulary only
(crate_kernel.py): their third-party dependencies are allowlisted, with a
backlog that only shrinks. (A domain -> infra dependency needs no check of its
own since the domain flip, 2026-12-05: both sit in T1, so the tier rule refuses
it; crate_domain.py and its `[domain_edges]` backlog retired then.) It holds an
adapter (T2) to the domain cores of its own domain (crate_domains.py, the
`[domains]` map), with a cross-domain backlog that only shrinks. And it reads
the sources for the one coupling the graph
cannot show, a `pub use` of another workspace crate (crate_reexports.py), held
to rules and a backlog of its own that only shrinks.

The dependency-direction rules in internal-docs/backend-architecture.md are
marked HARD and were enforced by nothing but review. This is the check that
turns them into a red build. Membership and the rules live beside this file in
`crate-layers.toml`; what fails a run is decided there, not here.

Dev-dependencies are exempt by rule, not by oversight: backend-architecture.md
argues the oxy-oltp -> agentic-connector case explicitly, and a dev-dep does not
propagate to consumers, so the lean shipped graph the rule protects is unchanged.

Run from anywhere in the repo:

    python3 scripts/ci/check-crate-layering.py              # check the workspace
    python3 scripts/ci/check-crate-layering.py --self-test  # check the checker
"""

from __future__ import annotations

import json
import subprocess
import sys
import tomllib
from pathlib import Path
from typing import NamedTuple

sys.path.insert(0, str(Path(__file__).parent))
import crate_reexports  # noqa: E402  (a sibling module, not an installed package)
import crate_domains  # noqa: E402  (a sibling module, not an installed package)
import crate_kernel  # noqa: E402  (a sibling module, not an installed package)
import crate_tiers  # noqa: E402  (a sibling module, not an installed package)

RULES_PATH = Path(__file__).with_name("crate-layers.toml")
AGENTIC_DIR = "crates/agentic/"


class Rule(NamedTuple):
    name: str
    from_layers: frozenset[str]  # layer names, or {"*"} for every crate
    except_layers: frozenset[str]
    forbid_layers: frozenset[str]
    forbid_crates: frozenset[str]
    why: str


class Violation(NamedTuple):
    rule: str
    source: str
    target: str
    why: str


class ConfigError(Exception):
    """The layer map or the rules are internally inconsistent."""


def load_rules(path: Path) -> tuple[dict[str, frozenset[str]], list[Rule]]:
    """Parse crate-layers.toml into a layer map and a rule list."""
    with open(path, "rb") as f:
        raw = tomllib.load(f)
    layers = {name: frozenset(crates) for name, crates in raw.get("layers", {}).items()}
    rules = []
    for entry in raw.get("rules", []):
        origin = entry["from"]
        rule = Rule(
            name=entry["name"],
            from_layers=frozenset([origin] if isinstance(origin, str) else origin),
            except_layers=frozenset(entry.get("except", [])),
            forbid_layers=frozenset(entry.get("forbid", [])),
            forbid_crates=frozenset(entry.get("forbid_crates", [])),
            why=entry["why"],
        )
        _validate_rule(rule, layers)
        rules.append(rule)
    if not rules:
        raise ConfigError(f"{path} defines no rules")
    return layers, rules


def _validate_rule(rule: Rule, layers: dict[str, frozenset[str]]) -> None:
    """A rule naming a layer that does not exist matches nothing, silently."""
    named = set(rule.except_layers) | {
        layer for layer in rule.forbid_layers if layer != "*agentic"
    }
    named |= {layer for layer in rule.from_layers if layer != "*"}
    unknown = sorted(named - layers.keys())
    if unknown:
        raise ConfigError(f"rule {rule.name!r} names undefined layer(s): {unknown}")


def _expand(rule: Rule, layers: dict[str, frozenset[str]]) -> frozenset[str]:
    """The set of crates this rule forbids depending on."""
    names = set(rule.forbid_layers)
    if "*agentic" in names:
        names.discard("*agentic")
        names |= {name for name in layers if name.startswith("agentic_")}
    forbidden = set(rule.forbid_crates)
    for layer in names:
        forbidden |= layers[layer]
    return frozenset(forbidden)


def _sources(
    rule: Rule,
    layers: dict[str, frozenset[str]],
    graph: dict[str, frozenset[str]],
) -> set[str]:
    """The crates this rule applies to: its layers, less its exceptions."""
    if "*" in rule.from_layers:
        sources = set(graph)
    else:
        sources = set().union(*(layers[layer] for layer in rule.from_layers))
    for layer in rule.except_layers:
        sources -= layers[layer]
    return sources


def check(
    layers: dict[str, frozenset[str]],
    rules: list[Rule],
    graph: dict[str, frozenset[str]],
) -> list[Violation]:
    """Every forbidden edge in `graph`, which maps a crate to its dependencies."""
    violations = []
    for rule in rules:
        sources = _sources(rule, layers, graph)
        forbidden = _expand(rule, layers)
        for source in sorted(sources & graph.keys()):
            for target in sorted(graph[source] & forbidden):
                if target != source:
                    violations.append(Violation(rule.name, source, target, rule.why))
    return violations


def validate_membership(
    layers: dict[str, frozenset[str]],
    known: frozenset[str],
    agentic: frozenset[str],
) -> list[str]:
    """Problems with the map itself: stale entries, and unplaced agentic crates."""
    problems = []
    for layer, crates in sorted(layers.items()):
        for crate in sorted(crates - known):
            problems.append(
                f"layer {layer!r} lists {crate!r}, which is not a workspace member"
            )
    placed = frozenset().union(*layers.values()) if layers else frozenset()
    for crate in sorted(agentic - placed):
        problems.append(
            f"{crate!r} lives under {AGENTIC_DIR} but is in no layer — "
            f"add it to a layer in {RULES_PATH.name}"
        )
    return problems


def graph_from_metadata(metadata: dict) -> dict[str, frozenset[str]]:
    """Crate -> its normal and build dependencies. Dev-dependencies are dropped."""
    packages = metadata.get("packages") or []
    if not packages:
        raise ConfigError("cargo metadata returned no packages")
    graph = {}
    for package in packages:
        graph[package["name"]] = frozenset(
            dep["name"]
            for dep in package.get("dependencies", [])
            if (dep.get("kind") or "normal") != "dev"
        )
    return graph


def features_from_metadata(metadata: dict) -> crate_kernel.Features:
    """Crate -> dependency -> the features its manifest declares on it, for the
    kernel's feature limits. Dev-dependencies are dropped, as in the graph; a
    normal and a build entry for one dependency are unioned. `default` is in the
    set unless the entry says `default-features = false`."""
    out: crate_kernel.Features = {}
    for package in metadata.get("packages") or []:
        declared: dict[str, set[str]] = {}
        for dep in package.get("dependencies", []):
            if (dep.get("kind") or "normal") == "dev":
                continue
            names = declared.setdefault(dep["name"], set())
            names.update(dep.get("features") or [])
            if dep.get("uses_default_features", True):
                names.add(crate_kernel.DEFAULT)
        out[package["name"]] = {
            name: frozenset(names) for name, names in declared.items()
        }
    return out


def agentic_members(metadata: dict) -> frozenset[str]:
    """Workspace members whose manifest sits under crates/agentic/."""
    root = metadata["workspace_root"].rstrip("/") + "/"
    return frozenset(
        package["name"]
        for package in metadata["packages"]
        if package["manifest_path"].startswith(root + AGENTIC_DIR)
    )


def workspace_metadata() -> dict:
    # No `--offline`: `--no-deps` resolves nothing, so this needs no network, and
    # verify-workspace-lints.py beside it already calls cargo the same way.
    out = subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"]
    )
    return json.loads(out)


def main(argv: list[str]) -> int:
    if "--self-test" in argv:
        return _self_test()

    layers, rules = load_rules(RULES_PATH)
    metadata = workspace_metadata()
    graph = graph_from_metadata(metadata)

    problems = validate_membership(
        layers, frozenset(graph), agentic_members(metadata)
    )
    if problems:
        print("The crate layer map is out of date:", file=sys.stderr)
        for problem in problems:
            print(f"  {problem}", file=sys.stderr)
        return 1

    violations = check(layers, rules, graph)
    if violations:
        print("Forbidden dependency edges:", file=sys.stderr)
        for violation in violations:
            print(f"  {violation.source} -> {violation.target}", file=sys.stderr)
            print(f"      rule: {violation.rule}", file=sys.stderr)
            print(f"      {violation.why}", file=sys.stderr)
        print(
            "\nThese rules come from internal-docs/backend-architecture.md and "
            f"crates/agentic/CLAUDE.md. If one is wrong, change it there and in "
            f"{RULES_PATH.name} — in the same PR, with the reason.",
            file=sys.stderr,
        )
        return 1

    with open(RULES_PATH, "rb") as f:
        raw = tomllib.load(f)
    tier_config = crate_tiers.load_tiers(raw)
    failures, summary = crate_tiers.check_tiers(
        tier_config, graph, agentic_members(metadata)
    )
    kernel_failures, kernel_notices = crate_kernel.check_kernel(
        crate_kernel.load_kernel(raw), graph, features_from_metadata(metadata)
    )
    failures += kernel_failures
    domain_failures, domain_backlog = _check_domains(raw, tier_config, graph, metadata)
    failures += domain_failures
    summary += "".join(f". Notice: {notice}" for notice in kernel_notices)
    reexport_failures, reexports = crate_reexports.run(
        crate_reexports.backlog_path(raw, RULES_PATH.parent),
        metadata, tier_config.tier_of, tier_config.exclude,
        _forbids(layers, rules, graph),
    )
    failures += reexport_failures
    summary += f"; {reexports} re-exports in the backlog"
    summary += f"; {domain_backlog} cross-domain adapter edges in the backlog"
    if failures:
        print(
            "Crate tiers, depth, kernel purity, domains and re-exports:",
            file=sys.stderr,
        )
        for failure in failures:
            print(f"  {failure}", file=sys.stderr)
        print(
            "\nThe tiers, kernel purity and why: "
            "internal-docs/crate-tiers.md; re-exports: backend-architecture.md, "
            "\"Crate tiers and depth\". A new "
            f"crate goes in a tier in {RULES_PATH.name}; never raise a ratchet number "
            "or add to a backlog.",
            file=sys.stderr,
        )
        return 1

    print(f"{len(graph)} crates, {len(rules)} rules, no violations; {summary}")
    return 0


def _check_domains(
    raw: dict, tier_config: crate_tiers.TierConfig, graph: dict[str, frozenset[str]],
    metadata: dict,
) -> tuple[list[str], int]:
    """(failures, backlog size) of the same-domain rule over the workspace graph,
    plus the custom-apps crates' Sentry marker (crate_domains.py)."""
    config = crate_domains.load_domains(raw)
    failures, backlog = crate_domains.check_domains(
        config, tier_config.tier_of, crate_tiers.internal_graph(graph, tier_config.exclude),
    )
    failures += crate_domains.sentry_marker_problems(config, crate_domains.lib_names(metadata))
    return failures, backlog


def _forbids(
    layers: dict[str, frozenset[str]],
    rules: list[Rule],
    graph: dict[str, frozenset[str]],
):
    """(consumer, target) -> the name of a rule forbidding that edge, or None:
    what the re-export check asks of a crate importing through a re-export."""
    table = [
        (rule.name, _sources(rule, layers, graph), _expand(rule, layers))
        for rule in rules
    ]

    def forbids(consumer: str, target: str) -> str | None:
        for name, sources, forbidden in table:
            if consumer != target and consumer in sources and target in forbidden:
                return name
        return None

    return forbids


# --- self-test -------------------------------------------------------------
#
# The rule engine is pure, so it is checked against synthetic graphs rather than
# against the workspace: a run that passes only because the real repo is clean
# would prove nothing about the rules.

_LAYERS = {
    "platform": frozenset({"oxy-config-loader", "oxy-shared"}),
    "agentic_core": frozenset({"agentic-core"}),
    "agentic_runtime": frozenset({"agentic-runtime"}),
    "agentic_infra": frozenset({"agentic-connector", "agentic-llm"}),
    "agentic_domain": frozenset({"agentic-analytics", "agentic-automation"}),
    "agentic_facade": frozenset({"agentic-pipeline"}),
    "agentic_transport": frozenset({"agentic-http"}),
    "airlayer_owner": frozenset({"oxy-airlayer-compat"}),
    "workspace_runtime": frozenset({"oxy-workspace-runtime"}),
    "config_adapter": frozenset({"oxy-config-loader"}),
    "domain_cores": frozenset({"oxy-tenancy", "oxy-surface-core", "agentic-analytics"}),
    "airconductor": frozenset({"oxy-airconductor", "oxy-airconductor-worker"}),
}


def _rules() -> list[Rule]:
    return load_rules(RULES_PATH)[1]


def _edge(source: str, target: str) -> dict[str, frozenset[str]]:
    return {source: frozenset({target})}


def _self_test_rules() -> int:
    """Each rule fires on a forbidden edge, and on no legal one.

    A flat table of 32 cases. ABC counts each case's assignments and
    conditions, so the score tracks how many rules are covered, which is the
    opposite of a warning. Splitting it further to get under the limit would
    move the number without making anything clearer — the exact gaming the
    edit-time hook's own guidance tells an agent not to do.
    """
    # bca: suppress(abc) -- a case table; the score tracks coverage, not tangle
    rules = _rules()
    passed = 0

    def case(name: str, graph: dict[str, frozenset[str]], expect: str | None) -> None:
        nonlocal passed
        found = [v.rule for v in check(_LAYERS, rules, graph)]
        if expect is None:
            assert not found, f"{name}: expected no violation, got {found}"
        else:
            assert expect in found, f"{name}: expected {expect}, got {found}"
        passed += 1

    case("platform importing agentic", _edge("oxy-shared", "agentic-llm"),
         "platform-never-agentic")
    case("core importing anything agentic", _edge("agentic-core", "agentic-runtime"),
         "core-is-pure")
    case("domain importing its sibling",
         _edge("agentic-analytics", "agentic-automation"), "domains-are-siblings")
    case("domain importing the facade",
         _edge("agentic-automation", "agentic-pipeline"), "domains-are-siblings")
    case("transport importing a domain",
         _edge("agentic-http", "agentic-analytics"),
         "transport-enters-through-the-facade")
    case("transport importing infrastructure",
         _edge("agentic-http", "agentic-llm"), "transport-enters-through-the-facade")
    case("infrastructure importing the runtime",
         _edge("agentic-connector", "agentic-runtime"), "infra-never-upward")
    case("runtime importing a domain",
         _edge("agentic-runtime", "agentic-analytics"), "runtime-above-core-only")
    case("airconductor importing the runtime",
         _edge("oxy-airconductor", "agentic-runtime"), "airconductor-below-runtime")
    case("airconductor's queue importing its worker",
         _edge("oxy-airconductor", "oxy-airconductor-worker"), "airconductor-below-runtime")
    case("airconductor importing core", _edge("oxy-airconductor", "agentic-core"), None)
    case("airconductor's worker importing the runtime",
         _edge("oxy-airconductor-worker", "agentic-runtime"), "airconductor-below-runtime")
    case("airconductor's worker importing its queue",
         _edge("oxy-airconductor-worker", "oxy-airconductor"), "airconductor-below-runtime")
    case("airconductor's worker importing core",
         _edge("oxy-airconductor-worker", "agentic-core"), None)
    case("airlayer outside its owner", _edge("oxy-config-loader", "airlayer"),
         "airlayer-has-one-owner")
    # No name rule covers `oxy` any more (depth G6): the tiers
    # refuse it to core, runtime, infrastructure and the domains, which
    # _self_test_shipped_tiers checks against the shipped tier map.

    # Allowed edges. Each of these is a real edge in the workspace today, so a
    # rule that flags one would fail the build on correct code.
    case("facade importing a domain",
         _edge("agentic-pipeline", "agentic-analytics"), None)
    case("facade importing the platform", _edge("agentic-pipeline", "oxy-config-loader"), None)
    case("transport importing the platform", _edge("agentic-http", "oxy-config-loader"), None)
    # oxy-shared is below everything, so no layer may be stopped from taking it.
    case("core importing oxy-shared", _edge("agentic-core", "oxy-shared"), None)
    case("a domain importing oxy-shared",
         _edge("agentic-automation", "oxy-shared"), None)
    case("transport importing the facade",
         _edge("agentic-http", "agentic-pipeline"), None)
    case("transport importing the runtime",
         _edge("agentic-http", "agentic-runtime"), None)
    case("infrastructure importing core and oxy-shared",
         {"agentic-connector": frozenset({"agentic-core", "oxy-shared"})}, None)
    case("domain importing infrastructure",
         _edge("agentic-analytics", "agentic-connector"), None)
    case("airlayer in its owner", _edge("oxy-airlayer-compat", "airlayer"), None)
    case("an unmapped crate", _edge("oxy-cameras", "oxy-shared"), None)
    case("the workspace runtime naming oxy", _edge("oxy-workspace-runtime", "oxy-config-loader"),
         "workspace-runtime-names-no-oxy")
    case("the workspace runtime naming the config ports",
         _edge("oxy-workspace-runtime", "oxy-config"), None)
    case("the config adapter naming a domain core", _edge("oxy-config-loader", "oxy-tenancy"),
         "config-adapter-names-no-domain")
    case("the config adapter naming its ports", _edge("oxy-config-loader", "oxy-config"), None)
    case("the config adapter naming infrastructure", _edge("oxy-config-loader", "oxy-compile"), None)
    case("the binary naming a domain core", _edge("oxy-server", "oxy-tenancy"), None)
    return passed


def _self_test_shipped_tiers() -> int:
    """The shipped tier map refuses `oxy` to every crate but oxy-server.

    These were the cases of the retired "one-upward-dependency" name rule. The
    tiers hold the same line now, so the cases run against the real map: moving
    `oxy` down a tier, or an agentic crate up one, fails here. `oxy` is a T2
    adapter (T3 from domain S7-5 until the domain flip), so the composition,
    the transport and the surfaces sit beside it and are refused it too
    (sideways); only the binary may take it.

    Since the domain flip it also holds what crate_domain.py held: a domain
    core and an infrastructure crate are both T1, so a dependency either way
    is refused by the tiers, and a dev-dependency stays exempt.
    """
    with open(RULES_PATH, "rb") as f:
        raw = tomllib.load(f)
    config = crate_tiers.load_tiers(raw)
    passed = 0
    refused = [
        ("agentic-core", "oxy-config-loader"),  # core importing oxy
        ("agentic-runtime", "oxy-config-loader"),  # runtime importing oxy (was oxy-project, deleted in S7-1)
        ("agentic-analytics", "oxy-config-loader"),  # a domain importing oxy, up a tier
        ("agentic-automation", "oxy-config-loader"),  # a domain importing oxy (was oxy-project)
        ("agentic-llm", "oxy-config-loader"),  # infrastructure importing oxy
        ("oxy-config", "oxy-config-loader"),  # the port importing its adapter
        ("agentic-pipeline", "oxy-config-loader"),  # the composition, sideways since S7-5
        ("agentic-http", "oxy-config-loader"),  # the transport, sideways since S7-5
        ("oxy-api-tenancy", "oxy-config-loader"),  # a surface, sideways since S7-5
        ("oxy-workspace-runtime", "oxy-config-loader"),  # the workspace runtime, sideways
        ("oxy-config-loader", "oxy-api-tenancy"),  # the adapter naming a surface, sideways
    ]
    for source, target in refused:
        found = crate_tiers.tier_violations(config, _edge(source, target))
        assert found == [(source, target)], f"{source} -> {target}: {found}"
        assert (source, target) not in config.allowed, (source, target)
        passed += 1
    # The binary sits above `oxy`, so it may take it.
    found = crate_tiers.tier_violations(config, _edge("oxy-server", "oxy-config-loader"))
    assert found == [], f"oxy-server -> oxy: {found}"
    passed += 1
    # `config-adapter-names-no-domain` forbids a hand-listed layer. Since the
    # flip, T1 holds the domain cores and infrastructure side by side, and `oxy`
    # (T2) may name infrastructure but no domain core. So every T1 crate must be
    # classified as exactly one: a new T1 crate in neither list fails here,
    # rather than being a domain `oxy` could name with no check refusing it.
    t1 = set(raw["tiers"]["t1"])
    cores = set(raw["layers"]["domain_cores"])
    infra = set(raw["layers"]["infrastructure"])
    assert not cores & infra, (
        f"[layers] domain_cores and infrastructure overlap: {sorted(cores & infra)}"
    )
    assert cores | infra == t1, (
        "[layers] domain_cores and infrastructure in crate-layers.toml must "
        f"together list exactly the t1 tier: unclassified {sorted(t1 - cores - infra)}, "
        f"not T1 {sorted((cores | infra) - t1)}"
    )
    passed += 1
    # Domain -> infra and infra -> domain are same-tier edges, so the tiers
    # refuse both (what [domain_edges] was the backlog for until the flip).
    for source, target in (("oxy-cameras", "oxy-git"), ("oxy-git", "oxy-cameras")):
        found = crate_tiers.tier_violations(config, _edge(source, target))
        assert found == [(source, target)], f"{source} -> {target}: {found}"
        passed += 1
    # A dev-dependency never reaches the graph, so it stays exempt; a normal or
    # build one is refused.
    for kind, expect in (("dev", 0), (None, 1), ("build", 1)):
        metadata = {"packages": [
            {"name": "oxy-cameras",
             "dependencies": [{"name": "oxy-git", "kind": kind}]},
            {"name": "oxy-git", "dependencies": []},
        ]}
        found = crate_tiers.tier_violations(config, graph_from_metadata(metadata))
        assert len(found) == expect, (kind, found)
        passed += 1
    return passed


def _self_test_parsing() -> int:
    """What cargo metadata becomes, and what it must refuse."""
    passed = 0

    # Dev-dependencies never reach the graph, so the documented and allowed
    # oxy-oltp -> agentic-connector edge cannot fail the build.
    dev_only = {
        "packages": [
            {
                "name": "oxy-oltp",
                "dependencies": [
                    {"name": "agentic-connector", "kind": "dev"},
                    {"name": "oxy-shared", "kind": None},
                ],
            }
        ]
    }
    graph = graph_from_metadata(dev_only)
    assert graph == {"oxy-oltp": frozenset({"oxy-shared"})}, graph
    passed += 1

    # A build-dependency does reach it.
    build_dep = {
        "packages": [
            {"name": "a", "dependencies": [{"name": "agentic-llm", "kind": "build"}]}
        ]
    }
    assert graph_from_metadata(build_dep) == {"a": frozenset({"agentic-llm"})}
    passed += 1

    # The kernel allowlist sees what cargo metadata becomes: a dev-dependency on
    # a T0 crate is exempt, a build-dependency is held to the list.
    kernel = crate_kernel.KernelConfig(
        frozenset({"oxy-shared"}), frozenset({"serde"}), {}, {}
    )
    tooled = {
        "packages": [
            {
                "name": "oxy-shared",
                "dependencies": [
                    {"name": "serde", "kind": None},
                    {"name": "tokio", "kind": "dev"},
                    {"name": "cc", "kind": "build"},
                ],
            }
        ]
    }
    failures, _ = crate_kernel.check_kernel(
        kernel, graph_from_metadata(tooled), features_from_metadata(tooled)
    )
    assert len(failures) == 1 and "oxy-shared -> cc" in failures[0], failures
    passed += 1

    # Feature limits read the manifest the same way: oxy-shared's shape on main,
    # a narrow normal tokio beside a `full` + `test-util` dev one. The dev entry
    # is exempt; default features count unless switched off.
    limited = crate_kernel.KernelConfig(
        frozenset({"oxy-shared"}), frozenset({"tokio"}), {}, {},
        {"tokio": frozenset({"sync", "rt"})},
    )
    shaped = {
        "packages": [
            {
                "name": "oxy-shared",
                "dependencies": [
                    {"name": "tokio", "kind": None, "features": ["sync", "rt"],
                     "uses_default_features": False},
                    {"name": "tokio", "kind": "dev",
                     "features": ["full", "test-util"], "uses_default_features": True},
                ],
            }
        ]
    }
    features = features_from_metadata(shaped)
    assert features == {"oxy-shared": {"tokio": frozenset({"sync", "rt"})}}, features
    graph = graph_from_metadata(shaped)
    assert crate_kernel.check_kernel(limited, graph, features) == ([], [])
    passed += 1

    # The workspace entry's `full`, inherited, fails; so does a build entry
    # that keeps default features.
    shaped["packages"][0]["dependencies"][0].update(
        features=["full"], uses_default_features=True
    )
    failures, _ = crate_kernel.check_kernel(
        limited, graph, features_from_metadata(shaped)
    )
    assert len(failures) == 1 and "['default', 'full']" in failures[0], failures
    shaped["packages"][0]["dependencies"][0].update(
        features=["rt"], uses_default_features=False
    )
    shaped["packages"][0]["dependencies"].append(
        {"name": "tokio", "kind": "build", "features": ["sync"]}
    )
    failures, _ = crate_kernel.check_kernel(
        limited, graph, features_from_metadata(shaped)
    )
    assert len(failures) == 1 and "['default']" in failures[0], failures
    passed += 1

    # An empty graph satisfies every rule vacuously, which must not read as green.
    try:
        graph_from_metadata({"packages": []})
    except ConfigError:
        passed += 1
    else:  # pragma: no cover
        raise AssertionError("empty metadata must raise")
    return passed


def _self_test_config() -> int:
    """The ways the layer map and the rule file can be wrong."""
    passed = 0

    # A rule naming a layer that does not exist matches nothing, silently.
    try:
        _validate_rule(
            Rule(
                "typo", frozenset({"platfrom"}), frozenset(), frozenset(),
                frozenset(), "",
            ),
            _LAYERS,
        )
    except ConfigError:
        passed += 1
    else:  # pragma: no cover
        raise AssertionError("an undefined layer in a rule must raise")

    # A layer entry naming a crate that no longer exists is a stale map.
    problems = validate_membership(
        {"platform": frozenset({"oxy-gone"})}, frozenset({"oxy-config-loader"}), frozenset()
    )
    assert problems and "not a workspace member" in problems[0], problems
    passed += 1

    # An agentic crate in no layer is unchecked, which is the failure the rule
    # exists to prevent.
    problems = validate_membership(
        {"platform": frozenset({"oxy-config-loader"})},
        frozenset({"oxy-config-loader", "agentic-new"}),
        frozenset({"agentic-new"}),
    )
    assert problems and "is in no layer" in problems[0], problems
    passed += 1

    # The shipped rule file must parse and cover every layer it names.
    layers, shipped = load_rules(RULES_PATH)
    assert len(shipped) >= 7, shipped
    assert "agentic_domain" in layers
    passed += 1
    return passed


def _self_test() -> int:
    passed = _self_test_rules() + _self_test_shipped_tiers()
    passed += _self_test_parsing() + _self_test_config()
    passed += crate_tiers.self_test() + crate_kernel.self_test()
    passed += crate_reexports.self_test() + crate_domains.self_test()
    # The shipped rules forbid the edge the re-export check exists to catch.
    layers, rules = load_rules(RULES_PATH)
    forbids = _forbids(layers, rules, {"agentic-http": frozenset()})
    assert forbids("agentic-http", "agentic-core") == "transport-enters-through-the-facade"
    assert forbids("agentic-http", "agentic-runtime") is None
    passed += 1
    with open(RULES_PATH, "rb") as f:
        raw = tomllib.load(f)
    crate_tiers.load_tiers(raw)  # the shipped tier map parses
    crate_kernel.load_kernel(raw)  # and so does the shipped kernel allowlist
    crate_domains.load_domains(raw)  # and the shipped domain map
    crate_reexports.load_backlog(  # and the shipped re-export backlog
        crate_reexports.backlog_path(raw, RULES_PATH.parent)
    )
    passed += 4
    print(f"self-test: {passed} cases passed")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

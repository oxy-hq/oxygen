"""Re-export leaks for check-crate-layering.py.

The dependency checks read Cargo edges, and a `pub use` is invisible to them. A
crate that re-exports another workspace crate's item hands that item to its own
dependents: they name it through a crate that does not own it, so a later move
breaks them, and a consumer can reach a crate the tiers or a `[[rules]]` rule
forbid it, with no edge in the graph to show it. So every such re-export is
either allowed by rule or listed, and the list only shrinks.

What counts: a bare `pub use` or `pub extern crate` in a member's `src/**` whose
path starts with another workspace crate the exporter depends on. `pub(crate)`
and the like are not re-exports. A `pub use` inside a private module still
counts: telling one apart needs the whole module tree, and the fix for it is
`pub(crate) use` anyway, so the check stays syntactic.

Allowed by rule:
- the exporter is T3 (oxy-server): nothing depends on the binary.
- the exportee is T0: kernel vocabulary is free to name from anywhere, so a
  second path to it hides no edge the tiers would refuse.
Neither rule holds for a **laundered** re-export: one that a consumer imports
through the exporter while a `[[rules]]` rule forbids that consumer to depend on
the exportee (agentic-http naming agentic-core through agentic-runtime). The
consumer side is found by scanning the consumer's `use` trees and code at the
re-export's defining module, under any name the consumer gives the exporter:
the full path, a glob over that module or one above it, or a module imported
(or aliased) and then qualified. It misses a name reached through a second
re-export (`pub use react::*` in lib.rs), a module alias stacked on another
alias, and anything under `tests/`.

Everything else is listed in reexport-backlog.toml, one line per item, keyed
`<exporter>[::<module>] <- <source path>`. An unlisted one fails with its
file:line; a listed one that is gone, or now allowed by rule, fails until its
line is deleted, as in `[tier_edges]`. Why: backend-architecture.md, "Crate
tiers and depth".
"""

from __future__ import annotations

import re
import tomllib
from pathlib import Path
from typing import Callable, Iterable, NamedTuple

import crate_tiers

# The default, and where messages point; crate-layers.toml `[reexports] backlog`
# names the file, relative to scripts/ci/.
BACKLOG = "scripts/ci/reexport-backlog.toml"

# Comments and literals are consumed whole, so a `pub use` in a doc comment or a
# string is not one. A block comment nests, so it is walked by hand.
_TOKEN = re.compile(
    "|".join((
        r"//[^\n]*",  # line comment, doc comments included
        r"/\*",  # block comment: walked by hand
        r'b?r(?P<h>#*)".*?"(?P=h)',  # raw string
        r'b?"(?:\\.|[^"\\])*"',  # string
        r"'(?:\\.|[^\\'\n])'",  # char literal (a lifetime is not one)
        r"""[^/"'br]+""",  # plain code, in one run
        r".",
    )),
    re.S,
)
_PUB_USE = re.compile(r"(?<![\w)])pub\s+(use|extern\s+crate)\s+([^;]*);", re.S)
_USE = re.compile(r"(?<![\w])use\s+([^;]*);", re.S)
_SKIP_ROOTS = frozenset({"crate", "self", "super", "$crate", "std", "core", "alloc"})


class Crate(NamedTuple):
    name: str
    lib: str | None  # the lib target's name, as Rust paths spell it
    normal: frozenset[str]  # normal + build dependencies (crate names)
    deps: dict[str, str]  # every declared dependency: Rust name -> crate name
    files: tuple[tuple[str, str], ...]  # (repo-relative path, module path)


class ReExport(NamedTuple):
    exporter: str
    exportee: str
    file: str
    line: int
    module: tuple[str, ...]
    segs: tuple[str, ...]  # the source path; the last is `*` for a glob
    alias: str | None

    @property
    def key(self) -> str:
        where = "::".join((self.exporter, *self.module))
        source = "::".join(self.segs) + (f" as {self.alias}" if self.alias else "")
        return f"{where} <- {source}"

    @property
    def leaf(self) -> str:
        return self.alias or self.segs[-1]


_COMMENT_EDGE = re.compile(r"/\*|\*/")


def _block_comment_end(src: str, i: int) -> int:
    """The index just past the (nested) block comment opening at `i`."""
    depth = 0
    for m in _COMMENT_EDGE.finditer(src, i):
        depth += 1 if m.group(0) == "/*" else -1
        if depth == 0:
            return m.end()
    return len(src)


def _blank(token: str) -> str:
    """A token as `strip` keeps it: comments go, literals become `""`."""
    if token.startswith("//"):
        return ""
    if token[-1] in "\"'" and (token[0] in "\"'" or len(token) > 1):
        return '""' + "\n" * token.count("\n")
    return token


def strip(src: str) -> str:
    """Source with comments and literals blanked; line numbers are kept."""
    out, i = [], 0
    while i < len(src):
        m = _TOKEN.match(src, i)
        if m.group(0) == "/*":
            j = _block_comment_end(src, i)
            out.append("\n" * src.count("\n", i, j))
            i = j
        else:
            out.append(_blank(m.group(0)))
            i = m.end()
    return "".join(out)


def _split_top(text: str) -> list[str]:
    parts, depth, cur = [], 0, []
    for ch in text:
        depth += (ch == "{") - (ch == "}")
        if ch == "," and depth == 0:
            parts.append("".join(cur))
            cur = []
        else:
            cur.append(ch)
    parts.append("".join(cur))
    return [p for p in parts if p.strip()]


Leaf = tuple[tuple[str, ...], "str | None"]


def _segments(text: str) -> tuple[str, ...]:
    return tuple(s.strip() for s in text.split("::") if s.strip())


def _leaf(prefix: tuple[str, ...], text: str) -> list[Leaf]:
    m = re.match(r"(.*?)\s+as\s+(\w+)\s*$", text, re.S)
    path, alias = (m.group(1), m.group(2)) if m else (text, None)
    segs = _segments(path)
    return [(prefix + segs, alias)] if segs else []


def _walk(prefix: tuple[str, ...], text: str) -> list[Leaf]:
    text = text.strip()
    brace = text.find("{")
    if brace < 0:
        return _leaf(prefix, text) if text else []
    if brace > 0:
        return _walk(prefix + _segments(text[:brace]), text[brace:])
    inner = _split_top(text[1 : text.rindex("}")])
    return [leaf for part in inner for leaf in _walk(prefix, part)]


def expand(tree: str) -> list[Leaf]:
    """A use tree -> (path, alias) per leaf; nested braces are expanded."""
    return _walk((), tree)


def _line(text: str, pos: int) -> int:
    return text.count("\n", 0, pos) + 1


_MOD_OR_BRACE = re.compile(r"(?<![\w])mod\s+(\w+)\s*\{|[{}]")


def _inline_modules(text: str) -> list[tuple[int, int, str]]:
    """(start, end, name) of every inline `mod name { ... }` block."""
    spans, stack, depth = [], [], 0
    for m in _MOD_OR_BRACE.finditer(text):
        if m.group(1) or m.group(0) == "{":
            depth += 1
            if m.group(1):
                stack.append((m.start(), depth, m.group(1)))
        else:
            if stack and stack[-1][1] == depth:
                start, _, name = stack.pop()
                spans.append((start, m.end(), name))
            depth -= 1
    return spans


def _enclosing(spans: list[tuple[int, int, str]], pos: int) -> tuple[str, ...]:
    return tuple(name for start, end, name in sorted(spans) if start < pos < end)


def _leaves(m: re.Match) -> list[Leaf]:
    if not m.group(1).startswith("extern"):
        return expand(m.group(2))
    e = re.match(r"\s*(\w+)(?:\s+as\s+(\w+))?", m.group(2))
    return [((e.group(1),), e.group(2))] if e else []


def _owner(crate: Crate, root: str, members: set[str]) -> str | None:
    """The workspace crate a path's first segment names, if not the exporter."""
    target = crate.deps.get(root)
    if root in _SKIP_ROOTS or target not in members or target == crate.name:
        return None
    return target


def _in_file(
    crate: Crate, path: str, module: tuple[str, ...], text: str, members: set[str]
) -> list[ReExport]:
    found, spans = [], None
    for m in _PUB_USE.finditer(text):
        spans = _inline_modules(text) if spans is None else spans
        where = (*module, *_enclosing(spans, m.start()))
        for segs, alias in _leaves(m):
            root = segs[0].lstrip(":")
            target = _owner(crate, root, members)
            if target:
                found.append(ReExport(
                    crate.name, target, path, _line(text, m.start()), where,
                    (root, *segs[1:]), alias,
                ))
    return found


def find_reexports(
    crates: dict[str, Crate], read: Callable[[str], str]
) -> list[ReExport]:
    """Every bare re-export of another workspace crate, in every member."""
    members = {c.name for c in crates.values()}
    return [
        item
        for crate in crates.values()
        for path, module in crate.files
        for item in _in_file(crate, path, module, read(path), members)
    ]


def _defines(text: str, name: str) -> bool:
    return bool(re.search(
        rf"\b(fn|struct|enum|trait|type|mod|const|static|union)\s+{re.escape(name)}\b"
        rf"|macro_rules!\s*{re.escape(name)}\b",
        text,
    ))


def launderers(
    reexports: Iterable[ReExport],
    crates: dict[str, Crate],
    forbids: Callable[[str, str], str | None],
    read: Callable[[str], str],
) -> dict[ReExport, list[tuple[str, str]]]:
    """Re-export -> [(consumer, rule)]: who imports it through the exporter
    while a `[[rules]]` rule forbids the consumer to depend on the exportee.

    Only a consumer with a normal dependency on the exporter counts, as rules
    exempt dev-dependencies. Its imports are matched at the re-export's
    defining module, by any of the consumer's names for the exporter: the full
    path, a glob over it or over a module above it, or a module imported (or
    aliased) and then qualified. See the module doc for what that misses."""
    imports: dict[str, tuple[set[Leaf], str]] = {}

    def of(consumer: str) -> tuple[set[Leaf], str]:
        if consumer not in imports:
            imports[consumer] = _imports_of(crates[consumer], read)
        return imports[consumer]

    out: dict[ReExport, list[tuple[str, str]]] = {}
    for item in reexports:
        for consumer in sorted(crates):
            if item.exporter not in crates[consumer].normal or consumer == item.exporter:
                continue
            rule = forbids(consumer, item.exportee)
            if rule and _imports(item, crates[consumer], *of(consumer), read):
                out.setdefault(item, []).append((consumer, rule))
    return out


def _imports_of(crate: Crate, read: Callable[[str], str]) -> tuple[set[Leaf], str]:
    """Every `use` path (with its alias) in a crate's sources, and the sources."""
    texts = [read(path) for path, _ in crate.files]
    paths = {
        (tuple(s.lstrip(":") for s in segs), alias)
        for text in texts
        for m in _USE.finditer(text)
        for segs, alias in expand(m.group(1))
    }
    return paths, "\n".join(texts)


# What a consumer can name at a module: every item (a glob over the module).
_EVERYTHING = "*"


def _qualified(text: str, segs: tuple[str, ...]) -> set[str]:
    """Names written in code as `<segs>::<name>`."""
    prefix = r"::".join(map(re.escape, segs))
    return set(re.findall(rf"(?<![\w:]){prefix}::(\w+)", text))


def _via_import(base: tuple[str, ...], path: tuple[str, ...], alias, text: str) -> set[str]:
    """The names at `base` that one consumer `use` path lets it write."""
    n = len(base)
    if path[-1] == "*":
        above = path[:-1]
        if above == base:
            return {_EVERYTHING}
        if base[: len(above)] == above:
            return _qualified(text, base[len(above):])
        return set()
    if path[:n] == base and len(path) > n:
        return {path[n]}
    module = path[:-1] if path[-1] == "self" else path
    if module and base[: len(module)] == module:
        return _qualified(text, (alias or module[-1], *base[len(module):]))
    return set()


def _names_at(base: tuple[str, ...], paths: set[Leaf], text: str) -> set[str]:
    names = _qualified(text, base)
    for path, alias in paths:
        names |= _via_import(base, path, alias, text)
    return names


def _imports(item: ReExport, consumer: Crate, paths, text, read) -> bool:
    """Does the consumer name this re-export, by any of its names for the exporter?"""
    roots = [rust for rust, name in consumer.deps.items() if name == item.exporter]
    names = set().union(*(_names_at((root, *item.module), paths, text) for root in roots))
    if _EVERYTHING in names or item.leaf in names:
        return True
    if item.leaf != "*":
        return False
    defining = read(item.file)
    return any(name != "self" and not _defines(defining, name) for name in names)


def load_backlog(path: Path) -> frozenset[str]:
    with open(path, "rb") as f:
        raw = tomllib.load(f)
    allowed = raw.get("allowed")
    if not isinstance(allowed, list) or not all(isinstance(a, str) for a in allowed):
        raise ValueError(f"{BACKLOG}: `allowed` must be a list of strings")
    if len(set(allowed)) != len(allowed):
        raise ValueError(f"{BACKLOG} lists an item twice")
    return frozenset(allowed)


def _new_failure(
    item: ReExport, key: str, tier_of: dict[str, int], by: list[tuple[str, str]]
) -> str:
    """The message for an unlisted re-export, with the fix that fits it."""
    a, b = tier_of.get(item.exporter), tier_of.get(item.exportee)
    head = f"{item.file}:{item.line}: {item.exporter} re-exports {'::'.join(item.segs)}"
    if not by:
        return (
            f"{head}: it hands {item.exportee}'s item (T{b}) to {item.exporter}'s "
            f"(T{a}) dependents, through a crate that does not own it. Import it from "
            f"{item.exportee} where it is used (or make it `pub(crate) use` if only "
            f"{item.exporter} needs it); never add it to {BACKLOG}. [{key}]"
        )
    who = "; ".join(
        f"{consumer} imports it through {item.exporter}, though rule {rule!r} forbids "
        f"{consumer} to depend on {item.exportee}"
        for consumer, rule in by
    )
    return (
        f"{head}: laundered. {who}. The consumer must stop naming it this way, not "
        f"import it from {item.exportee}: reach it through a port {item.exporter} "
        f"owns, or change the rule with its reason. The new import may be in the "
        f"consumer, not at this line. Never add it to {BACKLOG}. [{key}]"
    )


def check_reexports(
    reexports: list[ReExport],
    tier_of: dict[str, int],
    laundered: dict[ReExport, list[tuple[str, str]]],
    allowed: frozenset[str],
) -> tuple[list[str], int]:
    """(failures, backlog size)."""
    needs: dict[str, list[ReExport]] = {}
    for item in reexports:
        exporter, exportee = tier_of.get(item.exporter), tier_of.get(item.exportee)
        by_rule = exporter == crate_tiers.BINARY_TIER or exportee == 0
        if by_rule and item not in laundered:
            continue
        needs.setdefault(item.key, []).append(item)
    failures = [
        _new_failure(item, key, tier_of, laundered.get(item, []))
        for key in sorted(needs.keys() - allowed)
        for item in needs[key]
    ]
    failures += [
        f"{key!r} is listed in {BACKLOG} but is no longer a re-export that needs "
        f"listing (gone, or now allowed by rule). Good — delete its line in this PR."
        for key in sorted(allowed - needs.keys())
    ]
    return failures, len(needs)


def _lib_name(package: dict) -> str | None:
    libs = [t for t in package["targets"] if set(t["kind"]) & {"lib", "rlib", "proc-macro"}]
    return libs[0]["name"].replace("-", "_") if libs else None


def _files(package: dict, root: Path) -> tuple[tuple[str, tuple[str, ...]], ...]:
    src = Path(package["manifest_path"]).parent / "src"
    if not src.is_dir():
        return ()
    return tuple((str(f.relative_to(root)), _module(src, f)) for f in sorted(src.rglob("*.rs")))


def _crate(package: dict, lib_of: dict[str, str | None], root: Path) -> Crate:
    deps, normal = {}, set()
    for dep in package.get("dependencies", []):
        name = dep["name"]
        deps[(dep.get("rename") or lib_of.get(name) or name).replace("-", "_")] = name
        if (dep.get("kind") or "normal") != "dev":
            normal.add(name)
    return Crate(
        package["name"], lib_of[package["name"]], frozenset(normal), deps,
        _files(package, root),
    )


def crates_from_metadata(metadata: dict, exclude: Iterable[str]) -> dict[str, Crate]:
    root = Path(metadata["workspace_root"])
    members = set(metadata.get("workspace_members") or [])
    lib_of = {package["name"]: _lib_name(package) for package in metadata["packages"]}
    return {
        package["name"]: _crate(package, lib_of, root)
        for package in metadata["packages"]
        if package["name"] not in exclude and (not members or package["id"] in members)
    }


def _module(src: Path, f: Path) -> tuple[str, ...]:
    parts = list(f.relative_to(src).with_suffix("").parts)
    if parts in (["lib"], ["main"]):
        return ()
    if parts[-1] == "mod":
        parts = parts[:-1]
    return tuple(parts)


def backlog_path(raw: dict, ci_dir: Path) -> Path:
    """The backlog file `[reexports] backlog` names in crate-layers.toml."""
    section = raw.get("reexports")
    if not isinstance(section, dict) or not isinstance(section.get("backlog"), str):
        raise ValueError("crate-layers.toml has no [reexports] backlog = \"<file>\"")
    return ci_dir / section["backlog"]


def run(
    backlog: Path,
    metadata: dict,
    tier_of: dict[str, int],
    exclude: Iterable[str],
    forbids: Callable[[str, str], str | None],
) -> tuple[list[str], int]:
    """The check over the workspace: (failures, backlog size)."""
    root = Path(metadata["workspace_root"])
    crates = crates_from_metadata(metadata, exclude)
    cache: dict[str, str] = {}

    def read(path: str) -> str:
        if path not in cache:
            cache[path] = strip((root / path).read_text(errors="replace"))
        return cache[path]

    found = find_reexports(crates, read)
    laundered = launderers(found, crates, forbids, read)
    return check_reexports(found, tier_of, laundered, load_backlog(backlog))


# --- self-test -------------------------------------------------------------
#
# Synthetic crates and sources: a run that passes only because the real tree is
# clean would prove nothing about the check.

_SRC = {
    "k/src/lib.rs": "pub struct Word; pub mod inner { pub struct Deep; }",
    "i/src/lib.rs": "pub struct Client; pub struct Other;",
    "d/src/lib.rs": (
        "// pub use i::Commented;\n"
        'const S: &str = "pub use i::InString;";\n'
        "pub use k::Word;\n"  # kernel: allowed by rule
        "pub use i::Client;\n"  # T2 over T1: listed
        "pub(crate) use i::Other;\n"  # not a re-export
        "pub mod facade {\n    pub use {\n        k::inner::{\n            Deep as D,\n"
        "        },\n    };\n}\n"
    ),
    "t/src/lib.rs": "use d::facade::D;\n",  # forbidden from k: launders Deep
    "s/src/lib.rs": "pub use d::Client;\n",  # T3, the binary: allowed by rule
}


def _crates() -> dict[str, Crate]:
    def c(name, deps, files):
        return Crate(name, name, frozenset(deps), {d: d for d in deps}, files)
    return {
        "k": c("k", [], (("k/src/lib.rs", ()),)),
        "i": c("i", [], (("i/src/lib.rs", ()),)),
        "d": c("d", ["k", "i"], (("d/src/lib.rs", ()),)),
        "t": c("t", ["d"], (("t/src/lib.rs", ()),)),
        "s": c("s", ["d"], (("s/src/lib.rs", ()),)),
    }


_TIER = {"k": 0, "i": 1, "d": 2, "t": 2, "s": crate_tiers.BINARY_TIER}


def _run(src: dict[str, str], allowed: set[str], forbid=("t", "k")):
    crates = _crates()

    def read(path):
        return strip(src[path])

    def forbids(consumer, target):
        return "no-k" if (consumer, target) == forbid else None

    found = find_reexports(crates, read)
    laundered = launderers(found, crates, forbids, read)
    return found, check_reexports(found, _TIER, laundered, frozenset(allowed))


_LISTED = {"d <- i::Client", "d::facade <- k::inner::Deep as D"}


def self_test() -> int:
    passed = 0
    found, (failures, count) = _run(_SRC, _LISTED)
    keys = sorted(item.key for item in found)
    # Comments, strings and pub(crate) are not re-exports; nested braces expand.
    assert keys == ["d <- i::Client", "d <- k::Word", "d::facade <- k::inner::Deep as D",
                    "s <- d::Client"], keys
    assert failures == [] and count == 2, (failures, count)
    passed += 1
    # A planted, unlisted T2 -> T1 re-export fails with its file:line.
    planted = dict(_SRC, **{"d/src/lib.rs": _SRC["d/src/lib.rs"] + "pub use i::Other;\n"})
    _, (failures, _) = _run(planted, _LISTED)
    assert len(failures) == 1 and failures[0].startswith("d/src/lib.rs:"), failures
    assert "re-exports i::Other" in failures[0], failures
    passed += 1
    return passed + _self_test_rules()


def _self_test_rules() -> int:
    passed = 0
    # A stale entry fails until deleted.
    _, (failures, _) = _run(_SRC, _LISTED | {"d <- i::Gone"})
    assert len(failures) == 1 and "'d <- i::Gone' is listed" in failures[0], failures
    passed += 1
    # A kernel re-export a rule-forbidden consumer imports fails when unlisted,
    # naming the rule, though kernel re-exports are otherwise allowed.
    _, (failures, _) = _run(_SRC, {"d <- i::Client"})
    assert len(failures) == 1 and "rule 'no-k' forbids t" in failures[0], failures
    # Its fix is never "import it from the owner", the edge the rule forbids.
    assert "laundered" in failures[0] and "Import it from" not in failures[0], failures
    passed += 1
    # Without that consumer, the same kernel re-export is allowed by rule, so
    # its line goes stale.
    _, (failures, _) = _run(_SRC, _LISTED, forbid=("t", "nobody"))
    assert len(failures) == 1 and "is listed" in failures[0], failures
    passed += 1
    # A glob launders too when the consumer names an item the module doesn't own.
    glob = dict(_SRC, **{"d/src/lib.rs": "pub mod facade { pub use k::inner::*; }\n",
                         "t/src/lib.rs": "fn f() { let _ = d::facade::Deep; }\n"})
    _, (failures, _) = _run(glob, set())
    assert len(failures) == 1 and "forbids t" in failures[0], failures
    passed += 1
    return passed + _self_test_shapes()


def _self_test_shapes() -> int:
    passed = 0
    # The consumer shapes that reach the same item: a glob over its module, the
    # module imported (or aliased) and then qualified, and a renamed dependency.
    for consumer in ("use d::facade::*;\nfn f() -> D {}\n",
                     "use d::facade;\nfn f() -> facade::D {}\n",
                     "use d::{facade as fa};\nfn f() -> fa::D {}\n",
                     "use d::*;\nfn f() -> facade::D {}\n"):
        _, (failures, _) = _run(dict(_SRC, **{"t/src/lib.rs": consumer}), {"d <- i::Client"})
        # A root glob takes every root re-export too (`k::Word`): counted, on purpose.
        deep = [f for f in failures if f.endswith("[d::facade <- k::inner::Deep as D]")]
        assert len(deep) == 1 and "forbids t" in deep[0], (consumer, failures)
        passed += 1
    renamed = _crates()
    renamed["t"] = renamed["t"]._replace(deps={"dd": "d"})
    found = find_reexports(renamed, lambda p: strip(_SRC[p]))
    src = dict(_SRC, **{"t/src/lib.rs": "use dd::facade::D;\n"})
    laundered = launderers(found, renamed, lambda c, t: "no-k" if (c, t) == ("t", "k") else None,
                           lambda p: strip(src[p]))
    assert [i.key for i in laundered] == ["d::facade <- k::inner::Deep as D"], laundered
    passed += 1
    # Brace expansion and aliases.
    assert expand("a::{b, c::{d as e, *}}") == [
        (("a", "b"), None), (("a", "c", "d"), "e"), (("a", "c", "*"), None)]
    passed += 1
    return passed

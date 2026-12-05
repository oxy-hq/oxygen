"""Table-ownership report: which domains touch tables they do not own.

REPORT-ONLY. It prints what it finds and exits 0; it fails only on its own
internal errors, so the ownership map cannot silently rot: an unreadable config,
an `entity` module whose table is not in the map, a map entry for a table that no
longer exists, an owner that names no domain or crate. A later change makes the
findings fail against a shrink-only backlog, as `[domain_edges]` does.

A domain owns the tables it writes (internal-docs/backend-architecture.md, "Where
a crate lives"). A *touch* is one crate's `src/` (tests excluded) using one table:

- an `entity::<module>` use (`use` trees expanded, so braces, nesting, multiple
  lines, `self` and aliases count; `entity::prelude::<Alias>` is mapped through
  `prelude.rs`), or an inline `entity::<module>::..` path; or
- raw SQL in a string literal: `FROM|JOIN|INSERT INTO|UPDATE .. SET|DELETE FROM
  <table>`, case-insensitive, in a literal that reads as SQL (so a log message
  saying "update users" is not one).

Writes are told from reads by file: `<module>::ActiveModel`, a bare imported
`ActiveModel`, or `insert|update|delete(_many|_by_id)` on the module's `Entity`
(or its prelude alias), and `INSERT|UPDATE|DELETE` in SQL. The file-level
heuristic over-counts writes; it never counts a read as a write.

A touch is *outside* when the crate's domain differs from the table owner's
domain. Exemptions (scripts/ci/table-ownership.toml): composition crates; the
`contract` tables; `read_shared` tables for reads; `[readers]` crates for reads.
Domains come from `[domains]` in crate-layers.toml (crate_domains.load_domains), plus
`[domains_extra]` in the ownership file for crates that map does not cover. Its
`[domains.exempt]` crates are exempt here too, except the `[judged]` ones: the layering
check exempts those for dependency-shape reasons, but they touch tables, so theirs count.

Not seen: a glob (`use entity::*`, `entity::prelude::*`) names no table, so it is
counted apart; a table reached through a re-export of another crate; `format!`
built table names. Tables declared outside the `entity` crate are matched by their
module path (`agentic_runtime::lifecycle::entity::run`) and by SQL.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
import tomllib
from collections import Counter, defaultdict
from pathlib import Path
from typing import Callable, Iterator, NamedTuple

import crate_domains
import crate_reexports as rx

CI_DIR = Path(__file__).resolve().parent
OWNERSHIP = CI_DIR / "table-ownership.toml"
LAYERS = CI_DIR / "crate-layers.toml"
ENTITY_PACKAGE = "entity"

WRITE_FNS = ("insert", "insert_many", "update", "update_many", "delete", "delete_many", "delete_by_id")
_WRITE_CALL = "|".join(WRITE_FNS)


class OwnershipError(Exception):
    """The ownership map, or a source file it must attribute, is not usable."""


class Table(NamedTuple):
    name: str
    crate: str  # declaring package
    lib: str | None  # that package's lib name
    module: tuple[str, ...]  # module path inside the crate; the file stem for `entity`
    file: str


class Touch(NamedTuple):
    crate: str
    table: str
    kind: str  # "entity" | "sql"
    write: bool
    file: str
    line: int


class Config(NamedTuple):
    tables: dict[str, str]  # table -> owner (a domain or a crate)
    read_shared: frozenset[str]
    contract: frozenset[str]
    readers: frozenset[str]
    exempt: frozenset[str]
    domain_of: dict[str, str]  # crate -> domain

    @property
    def domains(self) -> frozenset[str]:
        return frozenset(self.domain_of.values())


# --------------------------------------------------------------------------- config


def _strings(value: object, where: str) -> list[str]:
    if not isinstance(value, list) or not all(isinstance(v, str) for v in value):
        raise OwnershipError(f"{where} must be a list of strings")
    return list(value)


def _domains(raw_layers: dict, raw: dict) -> tuple[dict[str, str], frozenset[str]]:
    """(crate -> domain, exempt crates): `[domains]` of crate-layers.toml through
    crate_domains.load_domains, plus `[domains_extra]` for crates it does not cover."""
    try:
        base = crate_domains.load_domains(raw_layers)
    except crate_domains.DomainConfigError as err:
        raise OwnershipError(f"crate-layers.toml domain map: {err}") from err
    judged = frozenset(_strings((raw.get("judged") or {}).get("crates", []), "[judged] crates"))
    if judged - base.exempt:
        raise OwnershipError(f"[judged] lists {sorted(judged - base.exempt)}, not in [domains.exempt]")
    out = dict(base.domain_of)
    for domain, crates in (raw.get("domains_extra") or {}).items():
        for crate in _strings(crates, f"[domains_extra] {domain}"):
            if crate in out or (crate in base.exempt and crate not in judged):
                raise OwnershipError(f"[domains_extra] lists {crate}, which crate-layers.toml [domains] already places")
            out[crate] = domain
    return out, base.exempt - judged


def load_config(raw: dict, raw_layers: dict) -> Config:
    tables = raw.get("tables")
    if not isinstance(tables, dict) or not all(isinstance(v, str) for v in tables.values()):
        raise OwnershipError("[tables] must map table -> owner (a string)")
    shared = raw.get("read_shared", {})
    read_shared = frozenset(t for k, v in shared.items() for t in _strings(v, f"[read_shared] {k}"))
    contract = frozenset(_strings(raw.get("contract", {}).get("tables", []), "[contract] tables"))
    readers = frozenset(_strings(raw.get("readers", {}).get("crates", []), "[readers] crates"))
    own_exempt = frozenset(_strings(raw.get("exempt", {}).get("crates", []), "[exempt] crates"))
    domain_of, exempt = _domains(raw_layers, raw)
    return Config(dict(tables), read_shared, contract, readers, exempt | own_exempt, domain_of)


def load_config_files(ownership: Path = OWNERSHIP, layers: Path = LAYERS) -> Config:
    try:
        with open(ownership, "rb") as f:
            raw = tomllib.load(f)
        with open(layers, "rb") as f:
            raw_layers = tomllib.load(f)
    except (OSError, tomllib.TOMLDecodeError) as err:
        raise OwnershipError(f"cannot read the ownership config: {err}") from err
    return load_config(raw, raw_layers)


def domain(config: Config, crate: str) -> str:
    return config.domain_of.get(crate, crate)  # an unmapped crate is its own domain


def owner_domain(config: Config, table: Table) -> str:
    owner = config.tables.get(table.name)
    if owner is None:
        return domain(config, table.crate)
    if owner in config.domains:
        return owner
    if owner in config.domain_of:
        return config.domain_of[owner]
    raise OwnershipError(f"[tables] {table.name} = {owner!r} names no domain and no crate")


# ------------------------------------------------------------------- source reading


_STR_TOKEN = re.compile(r'(?:b?r#*)?"')


def _raw_tokens(src: str) -> Iterator[tuple[str, str, int]]:
    """(token, text, line): a block comment is one token, its text the whole comment."""
    i, line = 0, 1
    while i < len(src):
        tok = rx._TOKEN.match(src, i).group(0)
        end = rx._block_comment_end(src, i) if tok == "/*" else i + len(tok)
        yield tok, src[i:end], line
        line += src.count("\n", i, end)
        i = end


def code_and_strings(src: str) -> Iterator[tuple[str, str, int]]:
    """(kind, text, line) runs of `src`: comments dropped, adjacent code coalesced,
    every string literal its own `str` run. Line numbers are of the run's start."""
    code: list[str] = []
    code_line = 1
    for tok, text, line in _raw_tokens(src):
        if len(tok) > 1 and _STR_TOKEN.match(tok):
            if code:
                yield "code", "".join(code), code_line
                code = []
            yield "str", tok, line
            continue
        if not code:
            code_line = line
        comment = tok == "/*" or tok.startswith("//")
        code.append("\n" * text.count("\n") + " " if comment else text)
    if code:
        yield "code", "".join(code), code_line


def _unquote(lit: str) -> str:
    return re.sub(r'^b?r?#*"|"#*$', "", lit)


_DERIVE = re.compile(r"\bDeriveEntityModel\b")
_TABLE_ATTR = re.compile(r"\btable_name\s*=\s*$")


def find_tables(src: str) -> list[str]:
    """Tables a file declares: a `table_name = "x"` in code beside `DeriveEntityModel`."""
    derives, names, prev = False, [], ""
    for kind, text, _ in code_and_strings(src):
        if kind == "code":
            derives |= bool(_DERIVE.search(text))
            prev = text
        else:
            if _TABLE_ATTR.search(prev):
                names.append(_unquote(text))
            prev = ""
    return names if derives else []


def discover_tables(crates: dict[str, rx.Crate], read: Callable[[str], str]) -> dict[str, Table]:
    found: dict[str, Table] = {}
    for crate in crates.values():
        for path, module in crate.files:
            for name in find_tables(read(path)):
                mod = (Path(path).stem,) if crate.name == ENTITY_PACKAGE else module
                if name in found and found[name].crate != crate.name:
                    raise OwnershipError(f"table {name} is declared in {found[name].crate} and {crate.name}")
                found.setdefault(name, Table(name, crate.name, crate.lib, mod, path))
    return found


def prelude_aliases(src: str) -> dict[str, str]:
    """`pub use super::apps::Entity as Apps;` -> {"Apps": "apps"} (module stem)."""
    code = "".join(t for k, t, _ in code_and_strings(src) if k == "code")
    out = {}
    for m in re.finditer(r"pub\s+use\s+([^;]*);", code, re.S):
        for segs, alias in rx.expand(m.group(1)):
            if len(segs) >= 3 and segs[-1] == "Entity" and alias:
                out[alias] = segs[-2]
    return out


def check_attribution(config: Config, tables: dict[str, Table]) -> list[str]:
    """Errors that mean the map no longer matches the code."""
    errors = []
    for t in sorted(tables.values()):
        if t.crate == ENTITY_PACKAGE and t.name not in config.tables:
            errors.append(
                f"entity module {t.file} declares table {t.name!r} with no owner: add it under [tables]"
            )
    for name in sorted(config.tables):
        if name not in tables:
            errors.append(f"[tables] lists {name!r}, which no crate declares: delete the line")
    for label, names in (
        ("[read_shared]", config.read_shared), ("[contract]", config.contract),
    ):
        for name in sorted(names - tables.keys()):
            errors.append(f"{label} lists {name!r}, which no crate declares: delete it")
    for t in tables.values():
        try:
            owner_domain(config, t)
        except OwnershipError as err:
            errors.append(str(err))
    return errors


# ------------------------------------------------------------------------ scanning

_TEST_FILE = re.compile(r"(?:^|/)(?:tests?|\w+_tests?)\.rs$|/tests?/")
_CFG_TEST = re.compile(r"#\[cfg\(test\)\]")


def _test_item_end(code: str, at: int) -> int:
    """The line just past the item a `#[cfg(test)]` at `at` guards: a block, or a `;`."""
    brace, semi = code.find("{", at), code.find(";", at)
    if brace < 0 or 0 <= semi < brace:
        return code.count("\n", 0, semi if semi >= 0 else len(code))
    depth = 0
    for i in range(brace, len(code)):
        depth += (code[i] == "{") - (code[i] == "}")
        if depth == 0:
            return code.count("\n", 0, i)
    return code.count("\n", 0, len(code))


def production_source(path: str, src: str) -> str:
    """`src` with test code blanked: a test file is empty, a `#[cfg(test)]` item loses
    its lines (line numbers are kept). A test's raw SQL is not a table touch."""
    if _TEST_FILE.search(path):
        return ""
    code = rx.strip(src)
    lines = src.split("\n")
    for m in _CFG_TEST.finditer(code):
        start, end = code.count("\n", 0, m.start()), _test_item_end(code, m.end())
        for n in range(start, min(end, len(lines) - 1) + 1):
            lines[n] = ""
    return "\n".join(lines)


_USE = re.compile(r"(?<![\w])use\s+([^;]*);", re.S)
_SQL_LOOKS = re.compile(r"\b(select|insert\s+into|update\s+\S+\s+set|delete\s+from)\b", re.I)
_SQL_TOUCH = re.compile(
    r"""\b(?P<verb>delete\s+from|insert\s+into|update|from|join)\s+
        (?:only\s+)?(?:"?public"?\.)?"?(?P<table>[a-z_][a-z0-9_]*)"?""",
    re.I | re.X,
)


class Resolver:
    """Maps a use path in one crate to the table it names."""

    def __init__(self, tables: dict[str, Table], aliases: dict[str, str]):
        self.tables = tables
        self.by_path = {((t.lib or t.crate), *t.module): t for t in tables.values() if t.crate != ENTITY_PACKAGE}
        self.entity_stem = {t.module[0]: t for t in tables.values() if t.crate == ENTITY_PACKAGE}
        self.aliases = {a: self.entity_stem[s] for a, s in aliases.items() if s in self.entity_stem}
        self.libs = {t.crate: (t.lib or t.crate) for t in tables.values()}

    def resolve(self, deps: dict[str, str], segs: tuple[str, ...]):
        """-> (table, rest_after_module) | ("glob", None) | None."""
        pkg = deps.get(segs[0])
        if pkg is None:
            return None
        if pkg == ENTITY_PACKAGE:
            return self._entity(segs[1:])
        lib = self.libs.get(pkg)
        for k in range(len(segs), 1, -1):
            hit = self.by_path.get((lib, *segs[1:k]))
            if hit is not None and hit.crate == pkg:
                return hit, segs[k:]
        return None


    def _entity(self, rest: tuple[str, ...]):
        """A path under the `entity` crate: a module, a prelude alias, or a glob."""
        if rest[:1] == ("prelude",) and rest[1:2] and rest[1] in self.aliases:
            return self.aliases[rest[1]], ("Entity", *rest[2:])
        if rest[:1] and rest[0] in self.entity_stem:
            return self.entity_stem[rest[0]], rest[1:]
        return ("glob", None) if rest[-1:] == ("*",) else None


def _bound_write(kind: str, name: str, code: str) -> bool:
    n = re.escape(name)
    if kind == "active":
        return bool(re.search(rf"\b{n}\b", code))
    if kind == "entity":
        return bool(re.search(rf"\b{n}\s*::\s*(?:{_WRITE_CALL})\b", code))
    if kind == "module":
        return bool(
            re.search(rf"\b{n}\s*::\s*ActiveModel\b", code)
            or re.search(rf"\b{n}\s*::\s*Entity\s*::\s*(?:{_WRITE_CALL})\b", code)
        )
    return False


def _rest_kind(rest: tuple[str, ...]) -> str:
    if rest == ("ActiveModel",):
        return "active"
    if rest == ("Entity",):
        return "entity"
    if rest in ((), ("self",)):
        return "module"
    return "other"


class Sites(dict):
    """table -> (any write, first line) for one file."""

    def note(self, table: str, write: bool, line: int) -> None:
        old = self.get(table)
        self[table] = (write or (old[0] if old else False), old[1] if old else line)


def _leaf_binding(hit, segs: tuple[str, ...], alias: str | None):
    """-> (table name, kind, bound name) for a resolved leaf, None for a glob."""
    table, rest = hit
    if table == "glob" or rest[-1:] == ("*",):
        return None
    return table.name, _rest_kind(rest), alias or (segs[-2] if segs[-1] == "self" else segs[-1])


def _use_leaves(crate: rx.Crate, stripped: str, res: Resolver, sites: Sites):
    """Resolve each `use` leaf; note the table it names. -> (bound names, glob count)."""
    bound: list[tuple[str, str, str]] = []  # (table, kind, name)
    globs = 0
    for m in _USE.finditer(stripped):
        line = rx._line(stripped, m.start())
        for segs, alias in rx.expand(m.group(1)):
            hit = res.resolve(crate.deps, segs)
            if hit is None:
                continue
            binding = _leaf_binding(hit, segs, alias)
            globs += binding is None
            if hit[0] != "glob":
                sites.note(hit[0].name, False, line)
            if binding:
                bound.append(binding)
    return bound, globs


def entity_touches(crate: rx.Crate, path: str, src: str, res: Resolver) -> tuple[Sites, int]:
    """Entity-module touches in one file -> ({table: (write, line)}, glob count)."""
    stripped = rx.strip(src)
    sites = Sites()
    bound, globs = _use_leaves(crate, stripped, res, sites)
    body = _USE.sub(lambda m: re.sub(r"[^\n]", " ", m.group(0)), stripped)
    for table, kind, name in bound:
        if _bound_write(kind, name, body):
            sites.note(table, True, sites[table][1])
    owners = {t.crate for t in res.tables.values()}
    for rust, pkg in crate.deps.items():
        if pkg == ENTITY_PACKAGE:
            _inline_entity(rust, body, res, sites.note)
        elif pkg in owners:
            _inline_other(rust, pkg, body, res, sites.note)
    return sites, globs


def _inline_entity(rust: str, body: str, res: Resolver, note) -> None:
    stems = "|".join(map(re.escape, res.entity_stem))
    tail = r"(?:\s*::\s*(?P<a>\w+)(?:\s*::\s*(?P<b>\w+))?)?"
    for m in re.finditer(rf"\b{re.escape(rust)}\s*::\s*(?P<m>{stems})\b{tail}", body):
        write = m["a"] == "ActiveModel" or (m["a"] == "Entity" and m["b"] in WRITE_FNS)
        note(res.entity_stem[m["m"]].name, write, body.count("\n", 0, m.start()) + 1)
    if res.aliases:
        names = "|".join(map(re.escape, res.aliases))
        for m in re.finditer(
            rf"\b{re.escape(rust)}\s*::\s*prelude\s*::\s*(?P<al>{names})\b(?:\s*::\s*(?P<f>\w+))?", body
        ):
            note(res.aliases[m["al"]].name, m["f"] in WRITE_FNS, body.count("\n", 0, m.start()) + 1)


def _inline_other(rust: str, pkg: str, body: str, res: Resolver, note) -> None:
    for t in res.tables.values():
        if t.crate != pkg:
            continue
        path = r"\s*::\s*".join(map(re.escape, (rust, *t.module)))
        for m in re.finditer(rf"\b{path}\b(?:\s*::\s*(?P<a>\w+)(?:\s*::\s*(?P<b>\w+))?)?", body):
            write = m["a"] == "ActiveModel" or (m["a"] == "Entity" and m["b"] in WRITE_FNS)
            note(t.name, write, body.count("\n", 0, m.start()) + 1)


def _literal_touches(lit: str, line: int, names: frozenset[str], sites: Sites) -> None:
    if not _SQL_LOOKS.search(lit):
        return
    has_select = bool(re.search(r"\bselect\b", lit, re.I))
    for m in _SQL_TOUCH.finditer(lit):
        verb, table = re.sub(r"\s+", " ", m["verb"].lower()), m["table"].lower()
        if table not in names:
            continue
        if verb == "update" and not re.match(r"\s+set\b", lit[m.end():], re.I):
            continue
        if verb in ("from", "join") and not has_select:
            continue
        sites.note(table, verb in ("delete from", "insert into", "update"), line + lit.count("\n", 0, m.start()))


def sql_touches(src: str, names: frozenset[str]) -> Sites:
    sites = Sites()
    for kind, text, line in code_and_strings(src):
        if kind == "str":
            _literal_touches(_unquote(text), line, names, sites)
    return sites


def scan(
    config: Config, crates: dict[str, rx.Crate], tables: dict[str, Table], read: Callable[[str], str],
    prelude_src: str = "",
) -> tuple[list[Touch], int]:
    """Every touch of a table by another crate, and the count of unresolved globs."""
    res = Resolver(tables, prelude_aliases(prelude_src))
    names = frozenset(tables)
    touches: list[Touch] = []
    globs = 0
    for crate in crates.values():
        for path, _ in crate.files:
            src = production_source(path, read(path))
            ent, g = entity_touches(crate, path, src, res)
            globs += g
            for name, (write, line) in ent.items():
                touches.append(Touch(crate.name, name, "entity", write, path, line))
            for name, (write, line) in sql_touches(src, names).items():
                touches.append(Touch(crate.name, name, "sql", write, path, line))
    return [t for t in touches if tables[t.table].crate != t.crate], globs


# ----------------------------------------------------------------------- reporting


class Outside(NamedTuple):
    crate: str
    table: str
    owner: str  # owning domain
    domain: str  # touching crate's domain
    write: bool
    sql_only: bool
    cls: str  # "", "read_shared"
    files: tuple[tuple[str, int], ...]


def _exempt(config: Config, crate: str, name: str, write: bool) -> bool:
    if crate in config.exempt or name in config.contract:
        return True
    return not write and (name in config.read_shared or crate in config.readers)


def _sites(ts: list[Touch]) -> tuple[tuple[str, int], ...]:
    """Every file:line, the writing sites first."""
    writes = {(t.file, t.line) for t in ts if t.write}
    return tuple(sorted({(t.file, t.line) for t in ts}, key=lambda f: (f not in writes, f)))


def outside_pairs(config: Config, tables: dict[str, Table], touches: list[Touch]) -> tuple[list[Outside], int]:
    """Touches that cross a domain, grouped by (crate, table); and how many exempt ones."""
    groups: dict[tuple[str, str], list[Touch]] = defaultdict(list)
    for t in touches:
        groups[(t.crate, t.table)].append(t)
    out, exempt = [], 0
    for (crate, name), ts in sorted(groups.items()):
        owner, mine = owner_domain(config, tables[name]), domain(config, crate)
        if mine == owner:
            continue
        write = any(t.write for t in ts)
        if _exempt(config, crate, name, write):
            exempt += 1
            continue
        cls = "read_shared" if name in config.read_shared else ""
        out.append(Outside(crate, name, owner, mine, write, all(t.kind == "sql" for t in ts), cls, _sites(ts)))
    return out, exempt


def summarize(pairs: list[Outside], exempt: int, globs: int) -> str:
    by_table = Counter(p.table for p in pairs)
    by_crate = Counter(p.crate for p in pairs)
    writes = sum(p.write for p in pairs)
    top = lambda c: ", ".join(f"{k} {v}" for k, v in c.most_common(5))  # noqa: E731
    return (
        f"{len(pairs)} outside touches on {len(by_table)} tables "
        f"({writes} with a write, {len(pairs) - writes} read-only; {exempt} more exempt; "
        f"{globs} glob imports unresolved); top tables: {top(by_table)}; top crates: {top(by_crate)}"
    )


def render(pairs: list[Outside]) -> str:
    lines = ["table (owner) <- crate (domain): R|W [sql-only] [read_shared]  first-site"]
    for p in sorted(pairs, key=lambda p: (p.table, p.crate)):
        flags = ("W" if p.write else "R") + (" sql-only" if p.sql_only else "") + (f" {p.cls}" if p.cls else "")
        file, line = p.files[0]
        more = f" (+{len(p.files) - 1} more)" if len(p.files) > 1 else ""
        lines.append(f"{p.table} ({p.owner}) <- {p.crate} ({p.domain}): {flags}  {file}:{line}{more}")
    return "\n".join(lines) + "\n"


# ---------------------------------------------------------------------------- main


def workspace_metadata() -> dict:
    return json.loads(subprocess.check_output(["cargo", "metadata", "--no-deps", "--format-version", "1"]))


def run(metadata: dict, config: Config, root: Path) -> tuple[str, str]:
    crates = rx.crates_from_metadata(metadata, ())
    cache: dict[str, str] = {}

    def read(path: str) -> str:
        if path not in cache:
            try:
                cache[path] = (root / path).read_text(encoding="utf-8")
            except OSError as err:
                raise OwnershipError(f"cannot read {path}: {err}") from err
        return cache[path]

    tables = discover_tables(crates, read)
    errors = check_attribution(config, tables)
    if errors:
        raise OwnershipError("\n  ".join(errors))
    entity = crates.get(ENTITY_PACKAGE)
    prelude = next((p for p, _ in entity.files if p.endswith("src/prelude.rs")), None) if entity else None
    touches, globs = scan(config, crates, tables, read, read(prelude) if prelude else "")
    pairs, exempt = outside_pairs(config, tables, touches)
    return summarize(pairs, exempt, globs), render(pairs)


# ------------------------------------------------------------------------ self-test


def _crate(name: str, deps: dict[str, str], files: dict[str, str], lib: str | None = None) -> rx.Crate:
    lib = lib or name.replace("-", "_")
    listed = tuple((f"crates/{name}/src/{p}", tuple(Path(p).with_suffix("").parts) if p != "lib.rs" else ()) for p in files)
    return rx.Crate(name, lib, frozenset(deps.values()), deps, listed)


_ENTITY_FILES = {
    "workspaces.rs": '#[sea_orm::model]\n#[derive(DeriveEntityModel)]\n#[sea_orm(table_name = "workspaces")]\npub struct Model {}',
    "users.rs": '#[derive(DeriveEntityModel)]\n#[sea_orm(table_name = "users")]\npub struct Model {}',
    "notes.rs": '#[derive(DeriveEntityModel)]\n#[sea_orm(table_name = "notes")]\npub struct Model {}',
    "audit_events.rs": '#[derive(DeriveEntityModel)]\n#[sea_orm(table_name = "audit_events")]\npub struct Model {}',
    "prelude.rs": "pub use super::users::Entity as Users;\npub use super::notes::Entity as Notes;\n",
    "lib.rs": '//! docs: #[sea_orm(table_name = "ghost")] DeriveEntityModel\nconst X: &str = r#"table_name = "spread""#;',
}
_CONFIG_RAW = {
    "tables": {"workspaces": "tenancy", "users": "identity", "notes": "notes", "audit_events": "tenancy"},
    "read_shared": {"directory": ["workspaces", "users"]},
    "contract": {"tables": ["audit_events"]},
    "readers": {"crates": ["reader"]},
}
_LAYERS = {
    "layers": {"domain_cores": []},
    "domains": {
        "tenancy": ["tenancy-core"], "identity": ["id-core"], "notes": ["notes-core"],
        "other": ["other"], "ownerless": ["reader", "writer"],
        "exempt": {"crates": ["server"]},
    },
}


_PLAIN = {**_CONFIG_RAW, "read_shared": {}}  # no exemptions, so every touch is reported


def _world(sources: dict[str, dict[str, str]]):
    deps = {"entity": ENTITY_PACKAGE, "rt": "rt"}
    crates = {"entity": _crate("entity", {}, _ENTITY_FILES, lib="entity")}
    crates["rt"] = _crate("rt", {}, {"lifecycle/entity/run.rs": '#[derive(DeriveEntityModel)]\n#[sea_orm(table_name = "rt_runs")]\n'})
    files = {f"crates/entity/src/{n}": s for n, s in _ENTITY_FILES.items()}
    files["crates/rt/src/lifecycle/entity/run.rs"] = '#[derive(DeriveEntityModel)]\n#[sea_orm(table_name = "rt_runs")]\n'
    for name, srcs in sources.items():
        crates[name] = _crate(name, deps, srcs)
        files.update({f"crates/{name}/src/{p}": s for p, s in srcs.items()})
    return crates, files


def _scan(sources: dict[str, dict[str, str]], raw: dict | None = None):
    crates, files = _world(sources)
    config = load_config(raw or _CONFIG_RAW, _LAYERS)
    tables = discover_tables(crates, files.__getitem__)
    assert not check_attribution(config, tables), check_attribution(config, tables)
    touches, globs = scan(config, crates, tables, files.__getitem__, files["crates/entity/src/prelude.rs"])
    pairs, exempt = outside_pairs(config, tables, touches)
    return {(p.crate, p.table): p for p in pairs}, exempt, globs, tables, config


def _expect(cond: bool, what: str) -> int:
    if not cond:
        raise AssertionError(what)
    return 1


def _self_test_attribution() -> int:
    crates, files = _world({})
    tables = discover_tables(crates, files.__getitem__)
    n = _expect(set(tables) == {"workspaces", "users", "notes", "audit_events", "rt_runs"},
                f"tables found {sorted(tables)}: a doc comment or a string must not declare one")
    n += _expect(tables["rt_runs"].module == ("lifecycle", "entity", "run"), "non-entity module path")
    config = load_config(_CONFIG_RAW, _LAYERS)
    n += _expect(owner_domain(config, tables["rt_runs"]) == "rt", "an unlisted table is owned by its crate's domain")
    n += _expect(owner_domain(config, tables["users"]) == "identity", "[tables] owner")
    # an entity module with no owner fails; so does a map entry for no table, a bad owner
    thin = {**_CONFIG_RAW, "tables": {k: v for k, v in _CONFIG_RAW["tables"].items() if k != "notes"}}
    errors = check_attribution(load_config(thin, _LAYERS), tables)
    n += _expect(any("notes" in e and "no owner" in e for e in errors), f"unattributed module: {errors}")
    stale = {**_CONFIG_RAW, "tables": {**_CONFIG_RAW["tables"], "gone": "tenancy"}}
    n += _expect(any("gone" in e for e in check_attribution(load_config(stale, _LAYERS), tables)), "stale entry")
    bad = {**_CONFIG_RAW, "tables": {**_CONFIG_RAW["tables"], "notes": "nobody"}}
    n += _expect(any("nobody" in e for e in check_attribution(load_config(bad, _LAYERS), tables)), "bad owner")
    try:
        load_config({"tables": 3}, _LAYERS)
        raise AssertionError("a malformed [tables] must fail")
    except OwnershipError:
        n += 1
    return n


def _self_test_imports() -> int:
    multi = (
        "use entity::{\n    users,\n    prelude::{Notes, Workspaces},\n"
        "    workspaces::{self, ActiveModel},\n};\nuse entity::prelude::*;\n"
    )
    found, _, globs, _, _ = _scan(raw=_PLAIN, sources={"writer": {"lib.rs": multi + "fn f() { let _ = ActiveModel::default(); }"}})
    n = _expect(set(found) == {("writer", "users"), ("writer", "notes"), ("writer", "workspaces")},
                f"brace and multi-line imports: {sorted(found)}")
    n += _expect(globs == 1, f"a prelude glob is counted apart ({globs})")
    n += _expect(found[("writer", "workspaces")].write, "a bare imported ActiveModel is a write")
    n += _expect(not found[("writer", "users")].write and not found[("writer", "notes")].write, "an import alone reads")
    inline = "fn f() { entity::notes::Entity::insert_many([]); let _ = entity::users::Entity::find(); }"
    found, *_ = _scan(raw=_PLAIN, sources={"writer": {"lib.rs": inline}})
    n += _expect(found[("writer", "notes")].write and not found[("writer", "users")].write, "inline paths: write vs read")
    alias = "use entity::prelude::Notes as N;\nfn f() { N::update_many(); }"
    found, *_ = _scan(raw=_PLAIN, sources={"writer": {"lib.rs": alias}})
    n += _expect(found[("writer", "notes")].write, "an aliased prelude Entity writes through the alias")
    rt = "use rt::lifecycle::entity::run::{self, ActiveModel};\nfn f() { run::Entity::find(); let _ = ActiveModel::default(); }"
    found, *_ = _scan(raw=_PLAIN, sources={"writer": {"lib.rs": rt}})
    n += _expect(("writer", "rt_runs") in found and found[("writer", "rt_runs")].write is True, "a non-entity module by path")
    return n


def _self_test_sql() -> int:
    multi = (
        'const A: &str = "SELECT id\n  FROM notes n\n  JOIN users u ON u.id = n.uid";\n'
        'const B: &str = r#"INSERT INTO rt_runs (id) VALUES ($1)"#;\n'
        'const C: &str = "failed to update users from notes";\n'  # prose, not SQL
        '// SELECT 1 FROM workspaces  (a comment)\n'
        'const D: &str = "UPDATE\n workspaces SET a = 1";\n'
        'const E: &str = "SELECT extract(epoch FROM created_at) FROM unrelated";\n'
    )
    found = sql_touches(multi, frozenset({"notes", "users", "rt_runs", "workspaces", "created_at"}))
    n = _expect(found.get("notes") == (False, 2) and found.get("users") == (False, 3), f"multi-line reads {found}")
    n += _expect(found.get("rt_runs", (False,))[0] is True, "INSERT INTO is a write")
    n += _expect(found["workspaces"][1] == 7, "a comment is not SQL (the first site is the UPDATE, not the comment)")
    n += _expect(found.get("workspaces", (False,))[0] is True, "UPDATE <table> SET across a newline is a write")
    n += _expect(sql_touches('const C: &str = "failed to update users from notes";', frozenset({"users", "notes"})) == {},
                 "prose is not SQL")
    return n


def _self_test_exemptions() -> int:
    src = {"lib.rs": "use entity::{users, workspaces, notes, audit_events};\nfn f() { workspaces::ActiveModel::default(); }"}
    found, exempt, _, _, _ = _scan({"writer": src, "reader": {"lib.rs": src["lib.rs"]}, "server": src, "tenancy-core": src})
    n = _expect(("server", "users") not in found and ("tenancy-core", "workspaces") not in found, "composition and owner are not outside")
    n += _expect(("writer", "audit_events") not in found, "a contract table is never reported")
    n += _expect(("writer", "users") not in found, "a read_shared read is exempt")
    n += _expect(found[("writer", "workspaces")].write and found[("writer", "workspaces")].cls == "read_shared",
                 "a read_shared write is reported")
    n += _expect(("reader", "notes") not in found and ("reader", "workspaces") in found,
                 "a reader-by-design crate's reads are exempt, its writes are not")
    n += _expect(("writer", "notes") in found and found[("writer", "notes")].owner == "notes", "plain table: reported")
    n += _expect(exempt > 0, "exempt touches are counted")
    gone = {"lib.rs": "#[cfg(test)]\nmod tests {\n  use entity::notes;\n  const Q: &str = \"SELECT * FROM users\";\n}\n"}
    found, *_ = _scan({"writer": gone, "other": {"tests.rs": "use entity::notes;"}})
    n += _expect(not found, f"test code is not scanned: {sorted(found)}")
    judged = {**_CONFIG_RAW, "read_shared": {}, "judged": {"crates": ["judge"]}, "domains_extra": {"other": ["judge"]}}
    layers = {**_LAYERS, "domains": {**_LAYERS["domains"], "exempt": {"crates": ["server", "judge"]}}}
    cfg = load_config(judged, layers)
    n += _expect("judge" not in cfg.exempt and cfg.domain_of["judge"] == "other" and "server" in cfg.exempt,
                 "a [judged] crate is placed and not exempt; the rest of [domains.exempt] is")
    prod = {"test_notice.rs": "use entity::notes;", "lib.rs": ""}
    found, *_ = _scan(raw=_PLAIN, sources={"writer": prod})
    n += _expect(("writer", "notes") in found, "a production module named test_*.rs is scanned")
    return n


def self_test() -> int:
    passed = 0
    for check in (_self_test_attribution, _self_test_imports, _self_test_sql, _self_test_exemptions):
        passed += check()
    shipped = load_config_files()  # the shipped files parse and name a domain map
    passed += _expect(bool(shipped.tables) and bool(shipped.domain_of), "shipped config is empty")
    print(f"crate_tables self-test: {passed} checks passed")
    return 0


def main(argv: list[str]) -> int:
    if "--self-test" in argv:
        return self_test()
    out = Path(argv[argv.index("--out") + 1]) if "--out" in argv else None
    try:
        metadata = workspace_metadata()
        config = load_config_files()
        summary, full = run(metadata, config, Path(metadata["workspace_root"]))
    except OwnershipError as err:
        print(f"table ownership: the map is out of date or unreadable:\n  {err}", file=sys.stderr)
        return 1
    print(f"table ownership (report-only): {summary}")
    if out:
        out.write_text(full, encoding="utf-8")
    else:
        print(full, end="")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

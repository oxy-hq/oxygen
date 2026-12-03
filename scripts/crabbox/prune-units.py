#!/usr/bin/env python3
"""Delete the build units under target/debug/build that the build just run does not use.

    prune-units.py <target/debug> <cargo build --message-format=json output> [--dry-run]

Why. Cargo keeps every compiled unit in target/debug/build/<package>/<hash>/, and the hash covers the
unit's dependency list. A push that edits a Cargo.toml therefore moves that crate, and every crate above
it up to oxy-server, to new directories. Cargo never deletes the old ones, and ci-cache.sh builds each
cache on the previous one, so they ride along in every later cache. Measured 2026-12-03: the
target-build archive grew by 190 to 300 MiB on each of the nine pushes that changed a manifest and by
nothing on the others; three hours into a chain, 4.9 GB of a 12.5 GB target/debug sat in 48 units no
build used, 3.65 GB of it seven old copies of the oxy-server executable.

What is live. The JSON output of a build that compiled nothing names every file the build uses
(`compiler-artifact` messages) and every build script's output directory (`build-script-executed`).
A unit directory holding one of those is live. Cargo names the artifacts of the package it was asked
to build (oxy-server's library and the `oxy` executable) only where it puts a hard link to them,
directly in target/debug, so for those the unit is the one holding the same file (same inode). When no
unit holds it, which would mean cargo copied instead of linking, nothing of that package is deleted.

What is deleted. Only <package>/<hash> directories whose <package> has a live unit and whose <hash>
is not one: an older build of a package this build still uses. A directory under build/ that no message
names is left alone, because a build script may have made it (rusty_v8's gn_out is one), and so is
everything outside build/.

It refuses to delete anything (exit 0, with the reason) when the layout is not the one above or when a
unit the build names is missing on disk: either means this script misreads the tree. pack-cache.sh runs
one more build afterwards and fails if that build compiles anything.
"""
import json
import os
import re
import shutil
import sys

HASH = re.compile(r"^[0-9a-f]{16}$")


def package_name(package_id):
    """The package's name from a cargo package id: `<source>#<name>@<version>`, or `<source>#<version>`
    when the name is the last part of the source's path."""
    source, _, fragment = (package_id or "").partition("#")
    if "@" in fragment:
        return fragment.split("@", 1)[0]
    return source.split("?", 1)[0].rstrip("/").rsplit("/", 1)[-1]


def inode(path):
    """(device, inode) of a file, or None when it is not there."""
    try:
        st = os.lstat(path)
    except OSError:
        return None
    return (st.st_dev, st.st_ino)


def files_under(path):
    for directory, _, files in os.walk(path):
        for name in files:
            yield os.path.join(directory, name)


def hash_dirs(package_dir):
    """The unit directories of one package: its subdirectories named by a 16-digit hash."""
    return [name for name in sorted(os.listdir(package_dir))
            if HASH.match(name) and os.path.isdir(os.path.join(package_dir, name))
            and not os.path.islink(os.path.join(package_dir, name))]


def artifacts(messages):
    """(package id or None, path) for every file and build-script output directory the messages name."""
    for line in messages:
        if not line.startswith("{"):
            continue
        try:
            message = json.loads(line)
        except ValueError:
            continue
        if message.get("reason") == "compiler-artifact":
            for name in message.get("filenames") or []:
                yield message.get("package_id"), name
        elif message.get("reason") == "build-script-executed" and message.get("out_dir"):
            yield None, message["out_dir"]


def unit_of(prefix, path):
    """(package directory, hash) when <path> is inside a unit directory under <prefix>, else None."""
    if not path.startswith(prefix):
        return None
    parts = path[len(prefix):].split(os.sep)
    if len(parts) >= 2 and HASH.match(parts[1]):
        return (parts[0], parts[1])
    return None


def named_units(build_dir, messages):
    """Returns (live, outside): the units the messages name by a path inside them, and, per package,
    the artifacts named by a path outside build/ (where cargo hard-links them)."""
    live, outside = set(), {}
    prefix = os.path.realpath(build_dir) + os.sep
    for package_id, name in artifacts(messages):
        path = os.path.realpath(name)
        unit = unit_of(prefix, path)
        if unit:
            live.add(unit)
        elif package_id is not None and not path.startswith(prefix):
            outside.setdefault(package_name(package_id), set()).add(path)
    return live, outside


def units_holding(package_dir, wanted):
    """Of the (device, inode) pairs in <wanted>, which unit directory of the package holds each."""
    found = {}
    for unit in hash_dirs(package_dir):
        held = {inode(path) for path in files_under(os.path.join(package_dir, unit))}
        found.update({key: unit for key in wanted & held})
    return found


def linked_units(build_dir, outside):
    """Returns (live, protected): the units that hold the artifacts cargo names outside build/, and the
    packages with such an artifact that no unit holds, none of whose units may be deleted."""
    live, protected = set(), set()
    for package, paths in outside.items():
        wanted = {inode(path) for path in paths} - {None}  # cargo names some files it did not write
        package_dir = os.path.join(build_dir, package)
        found = units_holding(package_dir, wanted) if wanted and os.path.isdir(package_dir) else {}
        live.update((package, unit) for unit in found.values())
        if len(found) < len(wanted):
            protected.add(package)
    return live, protected


def stale_units(build_dir, live, protected):
    """The unit directories that are older builds of a package the build still uses."""
    stale = []
    for package in sorted({package for package, _ in live} - protected):
        package_dir = os.path.join(build_dir, package)
        stale += [os.path.join(package_dir, unit) for unit in hash_dirs(package_dir) if (package, unit) not in live]
    return stale


def refusal(build_dir, live):
    """Why nothing may be deleted, or None."""
    if not live:
        return "the build's messages name no unit under build/"
    missing = [unit for unit in live if not os.path.isdir(os.path.join(build_dir, *unit))]
    if missing:
        return f"{len(missing)} of {len(live)} units the build names are not on disk (first: {'/'.join(missing[0])})"
    return None


def report(live, stale, protected, dry_run):
    freed = sum(os.lstat(path).st_size for unit in stale for path in files_under(unit))
    print(f"prune-units: {len(live)} units in use; {'would delete' if dry_run else 'deleted'} "
          f"{len(stale)} older units of the same packages, {freed / 1e9:.2f} GB")
    if protected:
        print(f"  left untouched, an artifact of theirs is in no unit: {', '.join(sorted(protected))}")
    by_package = {}
    for path in stale:
        package = os.path.basename(os.path.dirname(path))
        by_package[package] = by_package.get(package, 0) + 1
    for package, count in sorted(by_package.items(), key=lambda item: -item[1])[:8]:
        print(f"  {package}: {count}")


def main(argv):
    dry_run = "--dry-run" in argv
    args = [a for a in argv if a != "--dry-run"]
    if len(args) != 2:
        print(__doc__.split("\n\n")[1].strip(), file=sys.stderr)
        return 2
    build_dir = os.path.join(args[0], "build")
    if not os.path.isdir(build_dir):
        print(f"prune-units: no {build_dir}; not the cargo layout this script knows. Nothing deleted.")
        return 0
    with open(args[1], errors="replace") as messages:
        live, outside = named_units(build_dir, messages)
    linked, protected = linked_units(build_dir, outside)
    live |= linked
    why = refusal(build_dir, live)
    if why:
        print(f"prune-units: {why}. Nothing deleted.")
        return 0
    stale = stale_units(build_dir, live, protected)
    report(live, stale, protected, dry_run)
    if not dry_run:
        for path in stale:
            shutil.rmtree(path)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

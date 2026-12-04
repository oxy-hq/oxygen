#!/usr/bin/env python3
"""Runs on the box. Makes a source file's mtime change only when its content changes.

Cargo decides whether a workspace crate is fresh by comparing source mtimes with the mtime of the
artifacts it built. A prepared image carries artifacts built at image-build time, and the sync from
the laptop then stamps every file with the laptop's mtime, which says nothing about whether the file
differs from the one those artifacts were built from:

  * newer than the artifacts but identical in content: cargo rebuilds every workspace crate for nothing;
  * older than the artifacts but different in content (a branch edited last week, an image built
    yesterday): cargo calls the crate fresh and links the image's code. A stale binary, silently.

So this is a correctness step, not only a speed-up. It keeps a manifest of path -> (kind, size,
sha256, mtime) next to the artifacts. `record` writes it from the tree the artifacts were just built
from. `apply` runs after every sync: a file whose content matches the manifest gets the manifest's
mtime back, to the nanosecond (cargo records build-script inputs at that precision); a file that is
new or differs gets the current time and the manifest is updated, so a second `apply` leaves it alone.

Directories are covered too, keyed on the sorted names they hold: cargo takes the newest mtime of
everything under a `rerun-if-changed=<dir>` path, directories included.

    source-mtimes.py record <manifest>            # in the repo root, after the build has settled
    source-mtimes.py apply  <manifest> [--changed-list <file>]
"""

import argparse
import hashlib
import json
import os
import stat
import sys
import time

# Not inputs to the build, or written by it. `target` is skipped at the top level only, and so is
# `.pnpm-store`: when the build directory is its own filesystem (the local disk), pnpm keeps its
# store at the root of that filesystem, 56,000 files.
SKIP_ANYWHERE = {".git", "node_modules", ".crabbox", ".oxy-dev"}
SKIP_TOP_LEVEL = {"target", ".pnpm-store"}


def file_digest(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(1 << 20):
            h.update(chunk)
    return h.hexdigest()


def skipped(name, top):
    return name in SKIP_ANYWHERE or (top and name in SKIP_TOP_LEVEL)


def leaf_entry(path):
    """(kind, size, sha256, mtime_ns) for a file or a symlink, None for anything else."""
    st = os.lstat(path)
    if stat.S_ISLNK(st.st_mode):
        target = os.readlink(path).encode()
        return "l", len(target), hashlib.sha256(target).hexdigest(), st.st_mtime_ns
    if stat.S_ISREG(st.st_mode):
        return "f", st.st_size, file_digest(path), st.st_mtime_ns
    return None


def dir_entry(dirpath, names):
    """A directory's content is the sorted names it holds."""
    listing = "\0".join(sorted(names)).encode()
    return "d", len(listing), hashlib.sha256(listing).hexdigest(), os.lstat(dirpath).st_mtime_ns


def split_dirs(dirpath, dirnames, top):
    """(directories to descend into, symlinks to directories), both sorted, skipped names dropped."""
    kept = sorted(d for d in dirnames if not skipped(d, top))
    # os.walk lists a symlink to a directory under dirnames; it is a link here, not a directory.
    links = [d for d in kept if os.path.islink(os.path.join(dirpath, d))]
    return [d for d in kept if d not in links], links


def leaves(dirpath, names):
    """(name, entry) for each of the names that is a file or a symlink, in sorted order."""
    for name in sorted(names):
        entry = leaf_entry(os.path.join(dirpath, name))
        if entry is not None:
            yield name, entry


def scan(root):
    """Yield (relative path, kind, size, sha256, mtime_ns) for every directory, file and symlink."""
    for dirpath, dirnames, filenames in os.walk(root):
        rel_dir = os.path.relpath(dirpath, root)
        dirnames[:], links = split_dirs(dirpath, dirnames, rel_dir == ".")
        names = []
        for name, entry in leaves(dirpath, filenames + links):
            names.append(name)
            # normpath: a name in the root is "name", not "./name".
            yield (os.path.normpath(os.path.join(rel_dir, name)), *entry)
        yield (rel_dir, *dir_entry(dirpath, names + dirnames))


def write_manifest(path, entries):
    os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
    # A temporary name of its own per process. Two recipes started together in one directory (rjust from
    # a worktree's root and from one of its subdirectories) both write this file; with one shared name the
    # second rename found the file gone and the recipe died with FileNotFoundError before it built
    # anything (2026-12-04, 2 of 2 tries). The last rename wins, and both scanned the same tree.
    tmp = f"{path}.{os.getpid()}.tmp"
    with open(tmp, "w") as f:
        json.dump(entries, f, separators=(",", ":"))
    os.replace(tmp, path)


def record(root, manifest):
    entries = {rel: [kind, size, sha, mtime] for rel, kind, size, sha, mtime in scan(root)}
    write_manifest(manifest, entries)
    print(f"source-mtimes: recorded {len(entries)} paths in {manifest}")


def settle(path, entry, prev, now):
    """Give one path the mtime it should carry. Returns (mtime, "kept" | "restored" | "changed" | "dir")."""
    kind, size, sha, mtime = entry
    same = prev is not None and prev[:3] == [kind, size, sha]
    want = prev[3] if same else now
    if mtime != want:
        os.utime(path, ns=(want, want), follow_symlinks=False)
    if same:
        return want, "restored" if mtime != want else "kept"
    return want, "dir" if kind == "d" else "changed"


def report(total, restored, changed, removed, changed_list):
    if changed_list:
        with open(changed_list, "w") as f:
            f.writelines(f"{rel}\n" for rel in changed + removed)
    print(
        f"source-mtimes: {total} paths, {restored} given their recorded mtime back, "
        f"{len(changed)} new or changed (stamped now), {len(removed)} removed"
    )
    for rel in (changed + removed)[:20]:
        print(f"  changed: {rel}")
    if len(changed) + len(removed) > 20:
        print(f"  ... and {len(changed) + len(removed) - 20} more")


def apply(root, manifest, changed_list):
    with open(manifest) as f:
        old = json.load(f)
    now = time.time_ns()
    entries, changed, restored = {}, [], 0
    for rel, *entry in scan(root):
        want, outcome = settle(os.path.join(root, rel), entry, old.get(rel), now)
        entries[rel] = [*entry[:3], want]
        if outcome == "restored":
            restored += 1
        elif outcome == "changed":
            changed.append(rel)
    removed = sorted(rel for rel, e in old.items() if rel not in entries and e[0] != "d")
    write_manifest(manifest, entries)
    report(len(entries), restored, changed, removed, changed_list)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("command", choices=["record", "apply"])
    ap.add_argument("manifest")
    ap.add_argument("--root", default=os.getcwd(), help="repo root (default: cwd)")
    ap.add_argument("--changed-list", help="apply: write the new, changed and removed paths here")
    args = ap.parse_args()
    root = os.path.realpath(args.root)
    if args.command == "record":
        record(root, args.manifest)
    else:
        if not os.path.exists(args.manifest):
            sys.exit(f"source-mtimes: no manifest at {args.manifest}; nothing was built from a recorded tree")
        apply(root, args.manifest, args.changed_list)


if __name__ == "__main__":
    main()

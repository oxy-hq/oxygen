#!/usr/bin/env python3
"""Apply a hermit-queue patch to the checkout in the current directory, or refuse it.

The patch was written by an agent in another job (.github/workflows/hermit.yaml),
so it is checked here, in the job that holds the write token and runs nothing
from it. What is refused is read back from the index after `git apply --index`,
not from the patch's own account of itself:

  - anything under `.github/` (workflows and actions run with secrets);
  - a symlink or a submodule, created or changed.

Everything else lands in a pull request, where CI and a reviewer judge it as
they would a person's. The result is left staged; the caller commits it.

    python3 -I scripts/hermit/apply-patch.py <patch>
"""

from __future__ import annotations

import subprocess
import sys

REFUSED_PREFIXES = (".github/",)
# 120000 is a symlink, 160000 a submodule.
REFUSED_MODES = {"120000", "160000"}


def refusals(raw: bytes) -> list[str]:
    """Read `git diff --cached --raw --no-renames -z` and list what is refused."""
    out = []
    fields = raw.split(b"\0")
    for meta, path in zip(fields[0::2], fields[1::2]):
        old_mode, new_mode = meta.decode().lstrip(":").split()[:2]
        name = path.decode(errors="replace")
        if name.startswith(REFUSED_PREFIXES):
            out.append(f"{name}: changes under .github/ are not allowed")
        if {old_mode, new_mode} & REFUSED_MODES:
            out.append(f"{name}: symlinks and submodules are not allowed")
    return out


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    subprocess.run(["git", "apply", "--index", "--binary", sys.argv[1]], check=True)
    raw = subprocess.run(
        ["git", "diff", "--cached", "--raw", "--no-renames", "-z"],
        check=True,
        capture_output=True,
    ).stdout
    if not raw:
        print("::error::the patch changes nothing")
        return 1
    bad = refusals(raw)
    for line in bad:
        print(f"::error::refused: {line}")
    if bad:
        return 1
    subprocess.run(["git", "diff", "--cached", "--stat"], check=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())

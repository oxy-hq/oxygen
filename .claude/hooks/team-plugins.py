#!/usr/bin/env python3
"""The team's Claude Code plugins: the `enabledPlugins` in `.claude/settings.json`.

Listing a plugin there enables it but does not install it: a plugin whose source is
external (superpowers lives in obra/superpowers) is installed by each person once.
Until then it is missing without a word, which is how a teammate can go weeks
without a plugin the repo says everyone has.

  team-plugins.py check     SessionStart hook. Prints one line naming any team plugin
                            not installed for this checkout; silent when all are.
  team-plugins.py install   `just claude-setup`. Installs each missing one at user
                            scope, so every checkout and worktree slot gets it.

A plugin someone turned off in `.claude/settings.local.json` is their call: skipped.
Runs on Python 3.9, the python3 macOS ships, so annotations stay unevaluated.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path


def project_dir() -> Path:
    env = os.environ.get("CLAUDE_PROJECT_DIR")
    if env:
        return Path(env)
    try:
        out = subprocess.run(
            ["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True, check=True
        )
        return Path(out.stdout.strip())
    except (OSError, subprocess.CalledProcessError):
        return Path.cwd()


def enabled_plugins(path: Path) -> dict:
    try:
        return json.loads(path.read_text()).get("enabledPlugins", {}) or {}
    except (OSError, ValueError):
        return {}


def team_plugins(root: Path) -> list[str]:
    team = enabled_plugins(root / ".claude" / "settings.json")
    opted_out = {k for k, v in enabled_plugins(root / ".claude" / "settings.local.json").items() if v is False}
    return sorted(k for k, v in team.items() if v is True and k not in opted_out)


def installed_here(root: Path) -> set[str] | None:
    """Plugin ids that load in `root`: installed at user scope, or for this path."""
    try:
        out = subprocess.run(
            ["claude", "plugin", "list", "--json"], capture_output=True, text=True, timeout=20
        )
        entries = json.loads(out.stdout)
    except (OSError, ValueError, subprocess.TimeoutExpired):
        return None
    here = str(root.resolve())
    return {
        e["id"]
        for e in entries
        if isinstance(e, dict)
        and e.get("id")
        and (e.get("scope") == "user" or e.get("projectPath") in (here, str(root)))
    }


def main() -> int:
    mode = sys.argv[1] if len(sys.argv) > 1 else "check"
    if mode == "check" and not sys.stdin.isatty():
        sys.stdin.read()  # the hook's JSON payload; unused
    if not shutil.which("claude"):
        # A cloud session or CI: nothing to install with, and nothing to nag about.
        if mode == "install":
            print("claude is not on PATH; install Claude Code first: https://code.claude.com")
            return 1
        return 0

    root = project_dir()
    wanted = team_plugins(root)
    have = installed_here(root)
    if have is None:
        if mode == "install":
            print("`claude plugin list --json` failed; run /plugin inside Claude Code instead.")
            return 1
        return 0
    missing = [p for p in wanted if p not in have]

    if mode == "check":
        if missing:
            print(
                "Team plugins not installed for this checkout: "
                + ", ".join(missing)
                + ". Tell the user to run `just claude-setup`, then restart Claude Code."
            )
        return 0

    if not missing:
        print("Team plugins all installed: " + ", ".join(wanted))
        return 0
    failed = []
    for plugin in missing:
        print(f"==> claude plugin install {plugin} --scope user")
        if subprocess.run(["claude", "plugin", "install", plugin, "--scope", "user"]).returncode != 0:
            failed.append(plugin)
    if failed:
        print("Failed: " + ", ".join(failed) + ". Install them with /plugin inside Claude Code.")
        return 1
    print("Done. Restart Claude Code to load them.")
    return 0


if __name__ == "__main__":
    sys.exit(main())

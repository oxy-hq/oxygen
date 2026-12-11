#!/usr/bin/env python3
"""Find what finished agent sessions left running or on disk, and clean it up.

Parallel sessions each start dev servers, Docker containers and git worktrees, and
a session that ends (or is abandoned) rarely stops them. This reports three kinds of
leftover and, with --apply, removes the ones that are safe to remove:

  servers     A process listening on a TCP port that runs a dev runtime (node, vite,
              python, oxy, ...) and that no open session or terminal owns: its cwd is
              gone, or it is detached (nothing but dev runtimes and shells between it
              and launchd, so no tmux, ssh or terminal), has run longer than --hours
              and no live `claude` session works in its checkout. `just up`
              stacks are left to `just down`, except a stack whose checkout is gone.
  containers  An exited container older than --days, or a compose project whose
              directory is gone. `oxy-*` containers are shared and kept;
              testcontainers are test-gc's (`just test-gc`).
  worktrees   A worktree whose directory is gone (pruned), or whose branch is
              merged (and was committed to) or deleted upstream, whose HEAD has not
              moved for --hours, that no process has as its cwd and that has no
              uncommitted or untracked files. Only plain `git worktree`
              checkouts are removed: a `.claude/worktrees/*` one belongs to a Claude
              app session (archive the session; the app removes it), and a
              `just wt-claim` slot (in $OXY_WORKTREE_SLOTS or `<repo>-slots`, or
              holding a claim) is kept on purpose.

Never touched: a process under a live `claude` session or a terminal app, running
containers other than an orphaned compose project, dirty or unmerged worktrees.

    python3 scripts/reap.py                                  # this repo, report only
    python3 scripts/reap.py --root /Volumes/work --fetch     # every repo under a dir
    python3 scripts/reap.py --apply
    just reap --root /Volumes/work --apply
"""

import argparse
import datetime
import json
import os
import signal
import subprocess
import sys
import time

DEV_RUNTIMES = {
    "node", "bun", "deno", "python", "python3", "ruby", "java", "oxy", "vite",
    "uvicorn", "gunicorn", "pnpm", "npm", "yarn", "cargo", "go", "air",
}
TERMINAL_APPS = (".app/Contents/",)
# What may sit between a detached server and launchd: `pnpm dev &` leaves pnpm (or the
# `sh -c` that ran it) as the orphaned top. Anything else up there (tmux, screen, sshd,
# a login shell's terminal) is still alive and owns the server.
SHELLS = {"sh", "bash", "zsh", "fish", "dash", "nohup", "just", "make", "npx", "env"}
DEV_SLOTS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "dev-slots.py")


def run(*argv, cwd=None):
    """stdout of argv, or "" when it fails or is not installed."""
    try:
        p = subprocess.run(argv, cwd=cwd, capture_output=True, text=True, check=False)
    except FileNotFoundError:
        return ""
    return p.stdout if p.returncode == 0 else ""


def git(repo, *args):
    # fsmonitor off: a stale daemon hangs status in a worktree nobody opened in weeks.
    return run("git", "-c", "core.fsmonitor=false", "-C", repo, *args).strip()


# ── facts ────────────────────────────────────────────────────────────────────────


def parse_etime(s):
    """ps etime `[[dd-]hh:]mm:ss` -> seconds."""
    days, _, rest = s.strip().rpartition("-")
    parts = [int(x) for x in rest.split(":")]
    while len(parts) < 3:
        parts.insert(0, 0)
    h, m, sec = parts
    return (int(days or 0) * 24 + h) * 3600 + m * 60 + sec


def processes():
    procs = {}
    for line in run("ps", "-axo", "pid=,ppid=,pgid=,etime=,command=").splitlines():
        f = line.split(None, 4)
        if len(f) == 5:
            procs[int(f[0])] = {
                "pid": int(f[0]), "ppid": int(f[1]), "pgid": int(f[2]),
                "age": parse_etime(f[3]), "cmd": f[4], "cwd": None, "ports": [],
            }
    return procs


def lsof_fields(*args):
    """(pid, name) pairs from `lsof -F pn` output."""
    pid = None
    for line in run("lsof", "-nP", "-F", "pn", *args).splitlines():
        if line.startswith("p"):
            pid = int(line[1:])
        elif line.startswith("n") and pid is not None:
            yield pid, line[1:]


def attach_cwds_and_ports(procs):
    for pid, path in lsof_fields("-d", "cwd"):
        if pid in procs:
            procs[pid]["cwd"] = path
    for pid, addr in lsof_fields("-iTCP", "-sTCP:LISTEN"):
        if pid in procs:
            port = addr.rsplit(":", 1)[-1]
            if port not in procs[pid]["ports"]:
                procs[pid]["ports"].append(port)


def argv0(cmd):
    return os.path.basename(cmd.split()[0]) if cmd else ""


def is_claude_session(proc):
    return argv0(proc["cmd"]) == "claude"


def ancestors(proc, procs):
    seen = set()
    p = procs.get(proc["ppid"])
    while p and p["pid"] not in seen and p["pid"] > 1:
        seen.add(p["pid"])
        yield p
        p = procs.get(p["ppid"])


def checkout_root(path):
    """The worktree (or repo) a path sits in: the nearest dir holding `.git`."""
    d = path
    while d and d != os.path.dirname(d):
        if os.path.exists(os.path.join(d, ".git")):
            return d
        d = os.path.dirname(d)
    return None


def under(path, root):
    return path == root or path.startswith(root.rstrip("/") + "/")


def stack_records():
    base = os.environ.get("OXY_DEV_HOME") or os.path.join(
        os.environ.get("XDG_STATE_HOME") or os.path.expanduser("~/.local/state"), "oxy-dev"
    )
    d = os.path.join(base, "slots")
    recs = []
    for n in sorted(os.listdir(d)) if os.path.isdir(d) else []:
        try:
            with open(os.path.join(d, n)) as f:
                recs.append(json.load(f))
        except (OSError, ValueError):
            continue
    return recs


# ── servers ──────────────────────────────────────────────────────────────────────


def stack_of(pid, stacks):
    for rec in stacks:
        for role in ("backend", "frontend"):
            if (rec.get(role) or {}).get("pid") == pid:
                return rec
    return None


def is_dev_runtime(cmd):
    return argv0(cmd) in DEV_RUNTIMES or cmd.split()[0].endswith("/target/debug/oxy")


def live_owner(proc, procs):
    """Why an open session or terminal owns this process, or None."""
    for a in ancestors(proc, procs):
        if is_claude_session(a):
            return f"owned by live claude session pid {a['pid']}"
        if any(t in a["cmd"] for t in TERMINAL_APPS):
            return f"started from {argv0(a['cmd'].split('.app/')[0] + '.app')}"
    return None


def detached_from(proc, procs):
    """None when the server is orphaned, else the live ancestor that still owns it.

    Orphaned means every process from it up to launchd (pid 1) is a dev runtime or a
    shell: what `cmd &` in a session's short-lived shell leaves behind.
    """
    for a in [proc, *ancestors(proc, procs)]:
        name = argv0(a["cmd"]).lstrip("-")  # a login shell is `-zsh`
        if a is not proc and name not in DEV_RUNTIMES and name not in SHELLS:
            return f"parent {name} (pid {a['pid']}) is still running"
    top = ([proc, *ancestors(proc, procs)])[-1]
    if top["ppid"] not in (0, 1):
        return f"parent pid {top['ppid']} is still running"
    return None


def stack_verdict(proc, stacks):
    rec = stack_of(proc["pid"], stacks) or stack_of(proc["pgid"], stacks)
    if not rec:
        return None
    if not os.path.isdir(rec["repo"]):
        return "kill", f"`just up` stack slot {rec['slot']}, checkout gone"
    return "keep", f"`just up` stack slot {rec['slot']} (`just down` in {rec['repo']})"


def session_in_checkout(cwd, session_roots):
    root = checkout_root(cwd) if cwd else None
    return bool(root) and any(under(r, root) or under(root, r) for r in session_roots)


def classify_server(proc, procs, session_roots, stacks, max_age):
    """(action, reason) for a listening process: keep | kill."""
    if not is_dev_runtime(proc["cmd"]):
        return "keep", "not a dev runtime"
    cwd = proc["cwd"]
    if cwd and not os.path.isdir(cwd):
        return "kill", f"its directory is gone ({cwd})"
    owner = live_owner(proc, procs)
    if owner:
        return "keep", owner
    verdict = stack_verdict(proc, stacks)
    if verdict:
        return verdict
    if session_in_checkout(cwd, session_roots):
        return "keep", "a live claude session works in its checkout"
    parent = detached_from(proc, procs)
    if parent:
        return "keep", parent
    if proc["age"] < max_age:
        return "keep", f"detached, up {proc['age'] // 3600}h, may be in use"
    return "kill", f"detached, no session in its checkout, up {proc['age'] // 3600}h"


def plan_servers(procs, max_age):
    session_roots = [p["cwd"] for p in procs.values() if is_claude_session(p) and p["cwd"]]
    stacks = stack_records()
    out = []
    for proc in procs.values():
        if not proc["ports"] or proc["pid"] == os.getpid():
            continue
        action, why = classify_server(proc, procs, session_roots, stacks, max_age)
        label = f"pid {proc['pid']} :{','.join(proc['ports'])} {proc['cmd'][:70]}"
        out.append(("server", action, label, why, proc))
    return out


def stop(proc):
    # A session leader owns its children (vite's esbuild, pnpm's node): signal the group.
    target = -proc["pgid"] if proc["pgid"] == proc["pid"] else proc["pid"]
    for sig, wait in ((signal.SIGTERM, 5), (signal.SIGKILL, 1)):
        try:
            os.kill(target, sig)
        except ProcessLookupError:
            return True
        except PermissionError:
            return False
        deadline = time.time() + wait
        while time.time() < deadline:
            try:
                os.kill(proc["pid"], 0)
            except ProcessLookupError:
                return True
            time.sleep(0.2)
    return False


# ── containers ───────────────────────────────────────────────────────────────────


def docker_age_days(stamp):
    if not stamp or stamp.startswith("0001-"):
        return None
    t = datetime.datetime.fromisoformat(stamp.rstrip("Z").split(".")[0])
    now = datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None)
    return (now - t).total_seconds() / 86400


def classify_container(info, max_days):
    name = info["Name"].lstrip("/")
    labels = info["Config"].get("Labels") or {}
    state = info["State"]["Status"]
    if name.startswith("oxy-"):
        return "keep", "shared oxy data layer"
    if "org.testcontainers.managed-by" in labels:
        return "keep", "testcontainer (`just test-gc`)"
    workdir = labels.get("com.docker.compose.project.working_dir")
    if workdir and not os.path.isdir(workdir):
        return "remove", f"compose project's directory is gone ({workdir})"
    if state == "running":
        age = docker_age_days(info["State"].get("StartedAt"))
        if age is not None and age >= max_days:
            return "report", f"running {age:.0f}d, owner unknown: check it"
        return "keep", state
    age = docker_age_days(info["State"].get("FinishedAt")) or docker_age_days(info["Created"])
    if age is not None and age >= max_days:
        return "remove", f"{state} {age:.0f}d ago"
    return "keep", f"{state} recently"


def plan_containers(max_days):
    ids = run("docker", "ps", "-aq").split()
    infos = json.loads(run("docker", "inspect", *ids) or "[]") if ids else []
    out = []
    for info in infos:
        action, why = classify_container(info, max_days)
        label = f"{info['Name'].lstrip('/')} {info['Config']['Image'][:50]}"
        out.append(("container", action, label, why, info["Id"]))
    stopped_tc = sum(
        1 for i in infos
        if "org.testcontainers.managed-by" in (i["Config"].get("Labels") or {})
        and i["State"]["Status"] != "running"
    )
    if stopped_tc:
        out.append(("container", "report", f"{stopped_tc} stopped testcontainer(s)",
                    "`just test-gc --apply` removes them", None))
    return out


# ── worktrees ────────────────────────────────────────────────────────────────────


def repos_under(roots):
    found = []
    for root in roots:
        top = os.path.realpath(root)
        cands = [top] + [os.path.join(top, n) for n in sorted(os.listdir(top))]
        found += [c for c in cands if os.path.isdir(os.path.join(c, ".git"))]
    return list(dict.fromkeys(found))


def worktrees(repo):
    """git worktree list --porcelain, minus the main checkout."""
    out, cur = [], {}
    for line in git(repo, "worktree", "list", "--porcelain").splitlines() + [""]:
        if not line:
            if cur:
                out.append(cur)
            cur = {}
            continue
        key, _, val = line.partition(" ")
        cur[key] = val or True
    return out[1:]


def branch_states(repo, base):
    gone = set()
    for line in git(repo, "for-each-ref", "refs/heads",
                    "--format=%(refname:short)\t%(upstream:track)").splitlines():
        b, _, track = line.partition("\t")
        if track == "[gone]":
            gone.add(b)
    merged = set(git(repo, "branch", "--merged", base, "--format=%(refname:short)").split())
    return gone, merged


def default_base(repo):
    for ref in ("origin/HEAD", "origin/main", "origin/master", "main", "master"):
        if git(repo, "rev-parse", "--verify", "--quiet", ref):
            return ref
    return None


def git_dir(path):
    """A linked worktree's own git dir, from its `.git` file, or None."""
    try:
        with open(os.path.join(path, ".git")) as f:
            line = f.read().strip()
    except OSError:
        return None
    if not line.startswith("gitdir:"):
        return None
    d = line.removeprefix("gitdir:").strip()
    return d if os.path.isabs(d) else os.path.normpath(os.path.join(path, d))


def is_slot(path, repo):
    """A `just wt-claim` slot, found the way scripts/worktree-slot.py finds them."""
    slots = os.path.realpath(os.environ.get("OXY_WORKTREE_SLOTS") or f"{repo}-slots")
    if os.path.dirname(os.path.realpath(path)) == slots:
        return True
    gd = git_dir(path)
    return bool(gd) and os.path.exists(os.path.join(gd, "oxy-slot-claim"))


def last_touched(path):
    """Seconds since HEAD last moved in this worktree (checkout, commit, reset).

    Read from the worktree's own HEAD and HEAD reflog, which a read-only `git status`
    never writes, so running reap does not make a worktree look recent.
    """
    gd = git_dir(path)
    stamps = [os.path.getmtime(f) for f in (os.path.join(gd, "HEAD"), os.path.join(gd, "logs", "HEAD"))
              if os.path.exists(f)] if gd else []
    return time.time() - max(stamps) if stamps else None


def never_committed(repo, br):
    """True only when the branch's reflog is exactly its creation entry: it carried no work.

    An empty reflog (expired by gc, logAllRefUpdates off, git failed) proves nothing,
    so it answers False and the HEAD-age guard in classify_worktree decides.
    """
    entries = git(repo, "reflog", "show", "--format=%gs", f"refs/heads/{br}").splitlines()
    return len(entries) == 1 and entries[0].startswith("branch: Created from")


def is_done(wt, repo, base, gone, merged):
    br = wt.get("branch", "").removeprefix("refs/heads/")
    if br:
        if br in gone:
            return "branch deleted upstream"
        # A branch just cut from base is "merged" too; only one that carried work is done.
        return "branch merged" if br in merged and not never_committed(repo, br) else None
    head = wt.get("HEAD")
    if head and base and subprocess.run(
        ["git", "-C", repo, "merge-base", "--is-ancestor", head, base],
        capture_output=True, check=False,
    ).returncode == 0:
        return "detached at a merged commit"
    return None


def classify_worktree(wt, done, in_use, dirty, max_age):
    """(action, reason): prune | keep | report | remove.

    wt carries `slot` (a wt-claim slot) and `age` (seconds since its HEAD moved).
    """
    path = wt["worktree"]
    if wt.get("prunable") or not os.path.isdir(path):
        return "prune", "directory is gone"
    if wt.get("locked"):
        return "keep", "locked"
    if wt.get("slot"):
        return "keep", "`just wt-claim` slot"
    if in_use:
        return "keep", "a process works in it"
    if not done:
        return "keep", "branch not merged, or never committed to"
    if wt.get("age") is None or wt["age"] < max_age:
        return "keep", f"{done}, but its HEAD moved in the last {max_age // 3600:.0f}h"
    if dirty():
        return "report", f"{done}, but has uncommitted or untracked files"
    if "/.claude/worktrees/" in path:
        return "report", f"{done}: if its session is finished, archive it in the Claude app"
    return "remove", done


def plan_worktrees(roots, procs, fetch, max_age):
    cwds = [p["cwd"] for p in procs.values() if p["cwd"]]
    out = []
    for repo in repos_under(roots):
        if fetch:
            git(repo, "fetch", "--prune", "--quiet")
        base = default_base(repo)
        gone, merged = branch_states(repo, base) if base else (set(), set())
        for wt in worktrees(repo):
            path = wt["worktree"]
            wt["slot"] = is_slot(path, repo)
            wt["age"] = last_touched(path)
            done = is_done(wt, repo, base, gone, merged)
            in_use = any(under(c, path) for c in cwds)
            dirty = lambda p=path: bool(git(p, "status", "--porcelain"))  # noqa: E731
            action, why = classify_worktree(wt, done, in_use, dirty, max_age)
            out.append(("worktree", action, path, why, repo))
    return out


# ── apply ────────────────────────────────────────────────────────────────────────


def apply(items):
    pruned = set()
    for kind, action, label, _, ref in items:
        ok = True
        if action == "kill":
            ok = stop(ref)
        elif action == "remove" and kind == "container":
            ok = subprocess.run(["docker", "rm", "-f", ref], capture_output=True).returncode == 0
        elif action == "remove" and kind == "worktree":
            # No --force: git refuses a worktree that changed since it was checked.
            ok = subprocess.run(["git", "-C", ref, "worktree", "remove", label],
                                capture_output=True).returncode == 0
        elif action == "prune" and ref not in pruned:
            pruned.add(ref)
            ok = subprocess.run(["git", "-C", ref, "worktree", "prune"],
                                capture_output=True).returncode == 0
        else:
            continue
        print(f"{'done' if ok else 'FAILED':6} {action:7} {label}")


def parse_args():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--apply", action="store_true", help="act, not just report")
    ap.add_argument("--root", action="append", default=[],
                    help="scan every git repo directly under DIR (repeatable); "
                         "default: this repo")
    ap.add_argument("--hours", type=float, default=6.0,
                    help="a detached server, or a worktree whose HEAD moved, younger "
                         "than this may still be in use")
    ap.add_argument("--days", type=float, default=3.0,
                    help="an exited container younger than this is kept")
    ap.add_argument("--fetch", action="store_true",
                    help="git fetch --prune each repo first, so deleted branches show")
    ap.add_argument("--only", choices=["servers", "containers", "worktrees"],
                    action="append", help="limit to these kinds")
    ap.add_argument("-v", "--verbose", action="store_true", help="also list what is kept")
    return ap.parse_args()


def gather(args):
    kinds = set(args.only or ["servers", "containers", "worktrees"])
    roots = args.root or [git(os.getcwd(), "rev-parse", "--path-format=absolute",
                              "--git-common-dir").removesuffix("/.git")]
    procs = processes()
    attach_cwds_and_ports(procs)
    items = []
    if "servers" in kinds:
        items += plan_servers(procs, args.hours * 3600)
    if "containers" in kinds:
        items += plan_containers(args.days)
    if "worktrees" in kinds:
        items += plan_worktrees(roots, procs, args.fetch, args.hours * 3600)
    return items


def main():
    args = parse_args()
    items = gather(args)
    for kind, action, label, why, _ in items:
        if args.verbose or action != "keep":
            print(f"{action:7} {kind:9} {label}\n{'':18}{why}")
    acts = [i for i in items if i[1] in ("kill", "remove", "prune")]
    reports = sum(1 for i in items if i[1] == "report")
    print(f"\n{len(acts)} to clean up, {reports} to look at, "
          f"{len(items) - len(acts) - reports} kept")
    if args.apply:
        apply(acts)
    elif acts:
        print("report only; rerun with --apply")
    return 0


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""Decision rules of scripts/reap.py. Run: python3 scripts/reap.test.py

Only the pure classifiers are exercised: nothing here lists, signals or removes a
real process, container or worktree.
"""

import importlib.util
import os
import subprocess
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("reap", os.path.join(HERE, "reap.py"))
reap = importlib.util.module_from_spec(spec)
spec.loader.exec_module(reap)

HOUR = 3600


def proc(pid, ppid, cmd, **kw):
    p = {"pid": pid, "ppid": ppid, "pgid": pid, "age": 10 * HOUR, "cmd": cmd,
         "cwd": None, "ports": ["5173"]}
    p.update(kw)
    return p


class ServerTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = os.path.join(self.tmp.name, "wt")
        os.makedirs(os.path.join(self.repo, ".git"))

    def classify(self, p, procs=None, **kw):
        procs = procs or {p["pid"]: p}
        return reap.classify_server(
            p, procs, kw.get("sessions", []), kw.get("stacks", []), 6 * HOUR
        )

    def test_non_runtime_is_kept(self):
        p = proc(10, 1, "/usr/sbin/rapportd")
        self.assertEqual(self.classify(p)[0], "keep")

    def test_gone_directory_is_killed_even_under_a_session(self):
        claude = proc(5, 1, "/x/claude --output-format stream-json", ports=[])
        p = proc(10, 5, "node vite.js", cwd=os.path.join(self.tmp.name, "deleted"))
        self.assertEqual(self.classify(p, {5: claude, 10: p})[0], "kill")

    def test_child_of_live_claude_session_is_kept(self):
        claude = proc(5, 1, "/x/claude --output-format stream-json", ports=[])
        p = proc(10, 5, "node server.mjs", cwd=self.repo, age=100 * HOUR)
        self.assertEqual(self.classify(p, {5: claude, 10: p})[0], "keep")

    def test_terminal_app_child_is_kept(self):
        term = proc(5, 1, "/Applications/Ghostty.app/Contents/MacOS/ghostty", ports=[])
        p = proc(10, 5, "python3 -m http.server", cwd=self.repo, age=100 * HOUR)
        self.assertEqual(self.classify(p, {5: term, 10: p})[0], "keep")

    def test_detached_old_server_without_session_is_killed(self):
        p = proc(10, 1, "node vite.js", cwd=self.repo, age=15 * HOUR)
        self.assertEqual(self.classify(p)[0], "kill")

    def test_detached_young_server_is_kept(self):
        p = proc(10, 1, "node vite.js", cwd=self.repo, age=1 * HOUR)
        self.assertEqual(self.classify(p)[0], "keep")

    def test_detached_server_with_session_in_checkout_is_kept(self):
        sub = os.path.join(self.repo, "web")
        os.makedirs(sub)
        p = proc(10, 1, "node vite.js", cwd=sub, age=50 * HOUR)
        self.assertEqual(self.classify(p, sessions=[self.repo])[0], "keep")

    def test_server_under_tmux_is_kept_however_old(self):
        tmux = proc(3, 1, "tmux new -s dev", ports=[])
        shell = proc(4, 3, "-zsh", ports=[])
        p = proc(10, 4, "node vite.js", cwd=self.repo, age=100 * HOUR)
        verdict = self.classify(p, {3: tmux, 4: shell, 10: p})
        self.assertEqual(verdict[0], "keep")
        self.assertIn("tmux", verdict[1])

    def test_server_under_sshd_is_kept(self):
        sshd = proc(3, 1, "sshd: me@ttys001", ports=[])
        shell = proc(4, 3, "-bash", ports=[])
        p = proc(10, 4, "python3 -m http.server", cwd=self.repo, age=100 * HOUR)
        self.assertEqual(self.classify(p, {3: sshd, 4: shell, 10: p})[0], "keep")

    def test_server_whose_parent_is_unknown_is_kept(self):
        p = proc(10, 77, "node vite.js", cwd=self.repo, age=100 * HOUR)
        self.assertEqual(self.classify(p)[0], "keep")

    def test_orphaned_pnpm_tree_is_killed(self):
        pnpm = proc(4, 1, "pnpm dev", ports=[])
        p = proc(10, 4, "node vite.js", cwd=self.repo, age=15 * HOUR)
        self.assertEqual(self.classify(p, {4: pnpm, 10: p})[0], "kill")

    def test_registered_stack_is_left_to_just_down(self):
        p = proc(10, 1, "/r/target/debug/oxy serve", cwd=self.repo, age=50 * HOUR)
        rec = {"slot": 3, "repo": self.repo, "backend": {"pid": 10}}
        self.assertEqual(self.classify(p, stacks=[rec])[0], "keep")

    def test_registered_stack_of_a_gone_checkout_is_killed(self):
        p = proc(10, 1, "/r/target/debug/oxy serve", cwd=self.repo, age=1 * HOUR)
        rec = {"slot": 3, "repo": os.path.join(self.tmp.name, "gone"), "backend": {"pid": 10}}
        self.assertEqual(self.classify(p, stacks=[rec])[0], "kill")


def container(name, status, labels=None, started="2026-01-01T00:00:00Z",
              finished="2026-01-01T00:00:00Z"):
    return {"Name": "/" + name, "Created": started,
            "Config": {"Image": "img", "Labels": labels or {}},
            "State": {"Status": status, "StartedAt": started, "FinishedAt": finished}}


class ContainerTest(unittest.TestCase):
    def test_shared_oxy_containers_are_kept(self):
        self.assertEqual(reap.classify_container(container("oxy-postgres", "exited"), 3)[0], "keep")

    def test_testcontainers_are_left_to_test_gc(self):
        c = container("x", "exited", {"org.testcontainers.managed-by": "testcontainers"})
        self.assertEqual(reap.classify_container(c, 3)[0], "keep")

    def test_old_exited_container_is_removed(self):
        self.assertEqual(reap.classify_container(container("p3c-pg", "exited"), 3)[0], "remove")

    def test_recent_exited_container_is_kept(self):
        now = reap.datetime.datetime.now(reap.datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        c = container("x", "exited", finished=now, started=now)
        self.assertEqual(reap.classify_container(c, 3)[0], "keep")

    def test_compose_project_of_gone_dir_is_removed_even_running(self):
        c = container("p-minio-1", "running",
                      {"com.docker.compose.project.working_dir": "/nonexistent/wt"})
        self.assertEqual(reap.classify_container(c, 3)[0], "remove")

    def test_old_running_unknown_container_is_only_reported(self):
        self.assertEqual(reap.classify_container(container("elastic", "running"), 3)[0], "report")


def classify_wt(wt, done, in_use=False, dirty=False):
    return reap.classify_worktree(wt, done, in_use, lambda: dirty, 6 * HOUR)


def sh(cwd, *args):
    env = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1",
               GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@t", GIT_COMMITTER_NAME="t",
               GIT_COMMITTER_EMAIL="t@t")
    subprocess.run(["git", "-C", cwd, *args], check=True, capture_output=True, env=env)


class WorktreeTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def wt(self, *parts, age=100 * HOUR):
        path = os.path.join(self.tmp.name, *parts)
        os.makedirs(path)
        return {"worktree": path, "age": age}

    def test_missing_directory_is_pruned(self):
        wt = {"worktree": os.path.join(self.tmp.name, "gone")}
        self.assertEqual(classify_wt(wt, None)[0], "prune")

    def test_slot_in_use_or_unmerged_is_kept(self):
        slot = dict(self.wt("anything"), slot=True)
        self.assertEqual(classify_wt(slot, "branch merged")[0], "keep")
        plain = self.wt("plain")
        self.assertEqual(classify_wt(plain, "branch merged", in_use=True)[0], "keep")
        self.assertEqual(classify_wt(plain, None)[0], "keep")

    def test_recently_touched_merged_worktree_is_kept(self):
        wt = self.wt("fresh", age=1 * HOUR)
        self.assertEqual(classify_wt(wt, "detached at a merged commit")[0], "keep")
        unknown = self.wt("unknown", age=None)
        self.assertEqual(classify_wt(unknown, "branch merged")[0], "keep")

    def test_dirty_merged_worktree_is_only_reported(self):
        wt = self.wt("plain")
        self.assertEqual(classify_wt(wt, "branch merged", dirty=True)[0], "report")

    def test_app_worktree_is_only_reported(self):
        wt = self.wt("repo", ".claude", "worktrees", "x")
        self.assertEqual(classify_wt(wt, "branch merged")[0], "report")

    def test_clean_merged_plain_worktree_is_removed(self):
        wt = self.wt("plain")
        self.assertEqual(classify_wt(wt, "branch merged")[0], "remove")


class SlotAndBranchTest(unittest.TestCase):
    """Against a real repo: slot detection, HEAD age and never-committed branches."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = os.path.join(self.tmp.name, "repo")
        os.makedirs(self.repo)
        sh(self.repo, "init", "-q", "-b", "main")
        sh(self.repo, "commit", "-q", "--allow-empty", "-m", "base")

    def add(self, path, *args):
        sh(self.repo, "worktree", "add", "-q", *args, path)
        return path

    def test_slot_in_custom_slots_dir_is_recognised(self):
        custom = os.path.join(self.tmp.name, "elsewhere")
        os.makedirs(custom)
        slot = self.add(os.path.join(custom, "slot-1"), "--detach")
        self.assertFalse(reap.is_slot(slot, self.repo))
        with mock.patch.dict(os.environ, {"OXY_WORKTREE_SLOTS": custom}):
            self.assertTrue(reap.is_slot(slot, self.repo))

    def test_default_slots_dir_and_claim_file_are_recognised(self):
        os.makedirs(self.repo + "-slots")
        slot = self.add(os.path.join(self.repo + "-slots", "slot-2"), "--detach")
        self.assertTrue(reap.is_slot(slot, self.repo))
        claimed = self.add(os.path.join(self.tmp.name, "claimed"), "--detach")
        self.assertFalse(reap.is_slot(claimed, self.repo))
        open(os.path.join(reap.git_dir(claimed), "oxy-slot-claim"), "w").close()
        self.assertTrue(reap.is_slot(claimed, self.repo))

    def test_fresh_worktree_reads_as_just_touched(self):
        wt = self.add(os.path.join(self.tmp.name, "fresh"), "-b", "fresh")
        self.assertLess(reap.last_touched(wt), 60)

    def test_branch_cut_from_base_is_not_done_until_committed_to(self):
        wt = self.add(os.path.join(self.tmp.name, "feat"), "-b", "feat")
        entry = {"worktree": wt, "branch": "refs/heads/feat"}
        self.assertIsNone(reap.is_done(entry, self.repo, "main", set(), {"feat"}))
        sh(wt, "commit", "-q", "--allow-empty", "-m", "work")
        self.assertEqual(reap.is_done(entry, self.repo, "main", set(), {"feat"}), "branch merged")

    def test_only_a_creation_entry_means_never_committed(self):
        for out, want in (("branch: Created from origin/main", True),
                          ("commit: work", False), ("", False)):
            with mock.patch.object(reap, "git", return_value=out):
                self.assertEqual(reap.never_committed(self.repo, "b"), want, out)

    def test_merged_branch_with_an_expired_reflog_is_done(self):
        wt = self.add(os.path.join(self.tmp.name, "old"), "-b", "old")
        sh(wt, "commit", "-q", "--allow-empty", "-m", "work")
        sh(self.repo, "reflog", "expire", "--expire=all", "refs/heads/old")
        entry = {"worktree": wt, "branch": "refs/heads/old"}
        self.assertEqual(reap.is_done(entry, self.repo, "main", set(), {"old"}), "branch merged")


class EtimeTest(unittest.TestCase):
    def test_forms(self):
        self.assertEqual(reap.parse_etime("05:07"), 307)
        self.assertEqual(reap.parse_etime("02:00:01"), 7201)
        self.assertEqual(reap.parse_etime("3-01:00:00"), 3 * 86400 + 3600)


if __name__ == "__main__":
    unittest.main()

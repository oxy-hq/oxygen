#!/usr/bin/env python3
"""The seed's lock protocol in scripts/crabbox/shared-box.sh ("THE SEED'S LOCKS"), with a stub build.

Runs `shared-box.sh warm` for real against scratch directories (the RJUST_BOX_* overrides), with the
real scripts/build-lease.py, and plays a seeder with flock(1) on WARM_LOCK the way seed() takes it.
Linux only (flock(1), GNU stat), like the box. The settled-seed case needs reflinks, so TMPDIR must be
on XFS; this runs every case on a loop-mounted XFS, as the box's /work is:

    docker run --rm --privileged -v "$PWD:/repo:ro" -w /repo ubuntu:24.04 bash -c \\
      'apt-get -qq update && apt-get -qq install -y python3 rsync xfsprogs >/dev/null &&
       truncate -s 1G /x.img && mkfs.xfs -q -m reflink=1 /x.img && mkdir /x && mount -o loop /x.img /x &&
       TMPDIR=/x python3 scripts/crabbox/shared-box.test.py'
"""

import fcntl
import os
import shutil
import subprocess
import tempfile
import time
import unittest

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = ["scripts/crabbox/shared-box.sh", "scripts/crabbox/wait-restore.sh",
           "scripts/crabbox/source-mtimes.py", "scripts/build-lease.py"]
BUILD_SECONDS = 2


class SeedLocks(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.home, self.base, self.rj = (os.path.join(self.tmp, d) for d in ("home", "base", "rjust"))
        self.stage = os.path.join(self.rj, "seed-src")
        for tree in (self.base, self.stage):
            for rel in SCRIPTS:
                os.makedirs(os.path.dirname(os.path.join(tree, rel)), exist_ok=True)
                shutil.copy(os.path.join(REPO, rel), os.path.join(tree, rel))
        os.makedirs(os.path.join(self.base, "target"))
        with open(os.path.join(self.stage, ".rjust-commit"), "w") as f:
            f.write("c0ffee0000000000000000000000000000000000\n")
        self.lease_dir = os.path.join(self.home, ".cache", "oxy", "build-lease")
        os.makedirs(self.lease_dir)
        self.env = dict(os.environ, HOME=self.home, RJUST_BOX_BASE=self.base, RJUST_BOX_RJ_ROOT=self.rj,
                        RJUST_BOX_WT_ROOT=os.path.join(self.tmp, "wt"), OXY_BUILD_LEASE="on")
        self.env.pop("CI", None)
        self.env.pop("OXY_BUILD_LEASE_HELD", None)
        self.half = os.path.join(self.base, "half-built")
        self.held = []

    def tearDown(self):
        for f in self.held:
            f.close()
        shutil.rmtree(self.tmp)

    def hold_slot(self, i):
        f = open(os.path.join(self.lease_dir, f"slot-{i}.lock"), "a+")
        fcntl.flock(f, fcntl.LOCK_EX)
        self.held.append(f)
        return f

    def warm(self):
        # The stub build marks $BASE half-built for its whole duration.
        build = f"touch {self.half}; sleep {BUILD_SECONDS}; rm {self.half}"
        return subprocess.Popen(["bash", os.path.join(self.base, "scripts/crabbox/shared-box.sh"), "warm", "2",
                                 "bash", "-c", build], env=self.env, cwd=self.base,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)

    def seed_sees_half_built(self, wait):
        """A seeder: WARM_LOCK shared (waiting or not, as seed() does), then look at $BASE."""
        flag = "" if wait else "-n -E 75"   # flock's own "busy" would otherwise be exit 1, like test's
        r = subprocess.run(["bash", "-c", f"flock -s {flag} {self.rj}/warm.lock test -e {self.half}"],
                           env=self.env)
        return {0: "half-built", 1: "settled", 75: "lock busy"}[r.returncode]

    def wait_for(self, cond, timeout=10):
        end = time.time() + timeout
        while time.time() < end:
            if cond():
                return True
            time.sleep(0.05)
        return False

    def test_warm_queues_for_a_slot_without_blocking_seeders(self):
        a, b = self.hold_slot(0), self.hold_slot(1)
        w = self.warm()
        time.sleep(1)
        self.assertIsNone(w.poll(), "warm must wait for a build slot, not give up")
        self.assertFalse(os.path.exists(self.half), "no build may start while both slots are held")
        self.assertEqual(self.seed_sees_half_built(wait=False), "settled",
                         "a seeder must not wait while the warm only queues for a slot")
        a.close()
        self.held.remove(a)
        self.assertTrue(self.wait_for(lambda: os.path.exists(self.half)), "warm builds once a slot frees")
        out, _ = w.communicate(timeout=30)
        self.assertEqual(w.returncode, 0, out)
        self.assertIn("built at c0ffee000", out)
        self.assertTrue(os.path.exists(os.path.join(self.base, "target/.rjust-warm.json")))

    def test_a_seeder_never_sees_a_half_built_seed(self):
        w = self.warm()
        self.assertTrue(self.wait_for(lambda: os.path.exists(self.half)))
        self.assertEqual(self.seed_sees_half_built(wait=False), "lock busy",
                         "WARM_LOCK must be held exclusive while the seed is rewritten")
        self.assertEqual(self.seed_sees_half_built(wait=True), "settled",
                         "a waiting seeder gets the lock only after the build")
        w.communicate(timeout=30)

    def test_a_second_warm_returns_at_once(self):
        w = self.warm()
        self.assertTrue(self.wait_for(lambda: os.path.exists(self.half)))
        start = time.time()
        r = subprocess.run(["bash", os.path.join(self.base, "scripts/crabbox/shared-box.sh"), "warm", "2", "true"],
                           env=self.env, capture_output=True, text=True, timeout=10)
        self.assertLess(time.time() - start, BUILD_SECONDS)
        self.assertIn("already running", r.stdout)
        w.communicate(timeout=30)

    def reflinks(self):
        # The same test as shared-box.sh's reflink_ok: the seed's filesystem is XFS.
        r = subprocess.run(["stat", "-f", "-c", "%T", self.base], capture_output=True, text=True)
        return r.stdout.strip() == "xfs"

    def test_a_seeder_during_a_warm_clones_the_settled_seed_at_once(self):
        if not self.reflinks():
            self.skipTest("TMPDIR is not on a filesystem with reflinks (XFS); see the module docstring")
        unit = os.path.join(self.base, "target/debug/build/pkg/0123456789abcdef")
        os.makedirs(unit)
        with open(os.path.join(unit, "out"), "w") as f:
            f.write("v1")
        # The stub build rewrites the seed's unit, then holds it half-built for BUILD_SECONDS.
        build = f"echo v2 >{unit}/out; touch {self.half}; sleep {BUILD_SECONDS}; rm {self.half}"
        w = subprocess.Popen(["bash", os.path.join(self.base, "scripts/crabbox/shared-box.sh"), "warm", "2",
                              "bash", "-c", build], env=self.env, cwd=self.base,
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        self.assertTrue(self.wait_for(lambda: os.path.exists(self.half)))
        new = os.path.join(self.tmp, "wt", "new")
        os.makedirs(new)
        start = time.time()
        r = subprocess.run(["bash", os.path.join(self.base, "scripts/crabbox/shared-box.sh"), "seed-dir", new],
                           env=self.env, capture_output=True, text=True, timeout=30)
        took = time.time() - start
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.path.exists(self.half), "the warm build was still running when the seeding ended")
        self.assertLess(took, BUILD_SECONDS / 2, f"seeding waited for the warm build ({took:.1f}s)")
        self.assertIn("cloned the settled seed", r.stdout)
        with open(os.path.join(new, "target/debug/build/pkg/0123456789abcdef/out")) as f:
            self.assertEqual(f.read(), "v1", "a seeder during a warm gets the previous settled seed")
        out, _ = w.communicate(timeout=30)
        self.assertEqual(w.returncode, 0, out)
        self.assertIn("published the settled seed", out)
        with open(os.path.join(self.rj, "settled/target/debug/build/pkg/0123456789abcdef/out")) as f:
            self.assertEqual(f.read().strip(), "v2", "after the build, the settled seed is the new one")
        self.assertTrue(os.path.exists(os.path.join(self.rj, "settled/web-app/dist/index.html")),
                        "the stand-in shell is in the seed, built with it")

    def test_a_running_recipe_does_not_wait_on_the_warm(self):
        # A recipe in a seeded directory takes only a build slot. With the warm holding one of two slots,
        # the other is free.
        w = self.warm()
        self.assertTrue(self.wait_for(lambda: os.path.exists(self.half)))
        start = time.time()
        r = subprocess.run(["python3", os.path.join(self.base, "scripts/build-lease.py"), "true"],
                           env=dict(self.env, OXY_BUILD_SLOTS="2"), capture_output=True, text=True, timeout=10)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertLess(time.time() - start, BUILD_SECONDS, "the recipe must take the free slot at once")
        w.communicate(timeout=30)


if __name__ == "__main__":
    unittest.main()

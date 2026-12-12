#!/usr/bin/env python3
"""The seed's lock protocol in scripts/crabbox/shared-box.sh ("THE SEED'S LOCKS"), with a stub build;
its sweep, and its build-slot sizing ("BUILD SLOTS") and swap file ("SWAP"), with stub system commands.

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
import json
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


def stub_bin(tmp, stubs):
    """A directory of executable stubs, put first on PATH: {name: bash body}."""
    d = os.path.join(tmp, "bin")
    os.makedirs(d, exist_ok=True)
    for name, body in stubs.items():
        with open(os.path.join(d, name), "w") as f:
            f.write("#!/usr/bin/env bash\n" + body + "\n")
        os.chmod(os.path.join(d, name), 0o755)
    return d


class Sweep(unittest.TestCase):
    """shared-box.sh "the sweep": what a warm build did not use goes; everything it used stays."""
    STAMP, OLD, NEW = 1_000_000, 900_000, 1_100_000
    # Two targets share the name oxy, a lib (crates/composition/config-loader) and a bin (crates/server); each counts twice for its
    # test build, so oxy has 4 live directories and oxy_server 2.
    META = {"packages": [
        {"targets": [{"name": "oxy-server", "kind": ["lib"]}, {"name": "oxy", "kind": ["bin"]},
                     {"name": "build-script-build", "kind": ["custom-build"]}]},
        {"targets": [{"name": "oxy", "kind": ["lib"]}]},
        {"targets": [{"name": "oxy_authn", "kind": ["lib"]}]},
        {"targets": [{"name": "serde", "kind": ["lib"]}]}]}

    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.base = os.path.join(self.tmp, "base")
        self.debug = os.path.join(self.base, "target/debug")
        os.makedirs(os.path.join(self.tmp, "rj"))
        with open(os.path.join(self.tmp, "meta.json"), "w") as f:
            json.dump(self.META, f)

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def unit(self, pkg, h, atime):
        fp = os.path.join(self.debug, "build", pkg, h, "fingerprint")
        os.makedirs(fp)
        os.makedirs(os.path.join(self.debug, "build", pkg, h, "out"))
        f = os.path.join(fp, "lib-" + pkg)
        open(f, "w").close()
        os.utime(f, (atime, self.OLD))   # mtime old in every case: a fresh unit is read, not written

    def incr(self, name, mtime):
        d = os.path.join(self.debug, "incremental", name)
        os.makedirs(os.path.join(d, "s-session"))
        os.utime(os.path.join(d, "s-session"), (mtime, mtime))
        os.utime(d, (mtime, mtime))

    def sweep(self):
        cargo = stub_bin(self.tmp, {"cargo": "cat " + os.path.join(self.tmp, "meta.json")})
        r = subprocess.run(["bash", os.path.join(REPO, "scripts/crabbox/shared-box.sh"), "sweep-units",
                            str(self.STAMP)],
                           env=dict(os.environ, HOME=self.tmp, RJUST_BOX_BASE=self.base,
                                    PATH=cargo + ":" + os.environ["PATH"], RJUST_BOX_RJ_ROOT=os.path.join(self.tmp, "rj")),
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def left(self, sub):
        return sorted(os.listdir(os.path.join(self.debug, sub)))

    def test_build_units_go_by_what_the_build_read(self):
        self.unit("oxy-server", "aaaa", self.NEW)   # rebuilt or fresh: read by this build
        self.unit("oxy-server", "bbbb", self.OLD)   # an earlier main's hash
        self.unit("serde", "cccc", self.NEW)        # fresh: read, never written
        self.assertIn("swept 1 build units", self.sweep())
        self.assertEqual(self.left("build/oxy-server"), ["aaaa"])
        self.assertEqual(self.left("build/serde"), ["cccc"])

    def test_incremental_keeps_one_per_target_and_its_last_build(self):
        old, new = self.OLD, self.NEW
        self.incr("oxy_server-new1", new)       # compiled into by this build
        self.incr("oxy_server-old1", old)       # its lib test's: two targets have the name, so kept
        self.incr("oxy_server-old2", old - 7200)  # a third, from an earlier main: swept
        self.incr("serde-only1", old)           # not compiled this time: kept, so its next edit is incremental
        self.incr("oxy_authn-lib1", old)         # not compiled this time; its last build wrote both,
        self.incr("oxy_authn-test1", old - 600)  # ten minutes apart: kept
        self.incr("oxy_authn-prev1", old - 7200)  # an earlier main's: swept
        self.incr("oxy-bin1", new)              # only the bin was rebuilt ...
        self.incr("oxy-bintest1", new)
        self.incr("oxy-lib1", old)              # ... so the lib's two, hours older, stay
        self.incr("oxy-libtest1", old)
        self.incr("oxy-prev1", old - 7200)      # a fifth, one more than the targets: swept
        self.incr("vendored_dep-x1", old - 7200)  # no workspace target has this name: left alone
        self.assertIn("swept 3 incremental caches", self.sweep())
        self.assertEqual(self.left("incremental"), [
            "oxy-bin1", "oxy-bintest1", "oxy-lib1", "oxy-libtest1", "oxy_authn-lib1", "oxy_authn-test1",
            "oxy_server-new1", "oxy_server-old1", "serde-only1", "vendored_dep-x1"])

    def test_without_cargo_metadata_no_incremental_cache_goes(self):
        with open(os.path.join(self.tmp, "meta.json"), "w") as f:
            f.write("{}")
        self.incr("oxy-new1", self.NEW)
        self.incr("oxy-prev1", self.OLD - 7200)
        self.assertIn("not sweeping incremental", self.sweep())
        self.assertEqual(self.left("incremental"), ["oxy-new1", "oxy-prev1"])


class Slots(unittest.TestCase):
    """shared-box.sh "BUILD SLOTS": auto by vCPUs, capped by memory; a number as it is."""

    def slots(self, want, cpus, mem_gib, cmd="slots"):
        tmp = tempfile.mkdtemp()
        try:
            meminfo = os.path.join(tmp, "meminfo")
            with open(meminfo, "w") as f:
                # MemTotal is a little under the instance's nominal memory, as on the box.
                f.write(f"MemTotal:       {int(mem_gib * 1048576 * 0.97)} kB\nMemFree:  1 kB\n")
            path = stub_bin(tmp, {"nproc": f"echo {cpus}"})
            r = subprocess.run(["bash", os.path.join(REPO, "scripts/crabbox/shared-box.sh"), cmd, want],
                               env=dict(os.environ, PATH=path + ":" + os.environ["PATH"], HOME=tmp,
                                        RJUST_BOX_MEMINFO=meminfo),
                               capture_output=True, text=True)
            return r.stdout.strip() if r.returncode == 0 else f"exit {r.returncode}"
        finally:
            shutil.rmtree(tmp)

    def test_auto_sizes_by_instance(self):
        self.assertEqual(self.slots("auto", 16, 32), "3", "c9gd.4xlarge")
        self.assertEqual(self.slots("auto", 8, 32), "2", "m9gd.2xlarge, the fallback")
        self.assertEqual(self.slots("auto", 8, 64), "2", "r9gd.2xlarge")
        self.assertEqual(self.slots("auto", 16, 16), "1", "memory caps it")
        self.assertEqual(self.slots("auto", 2, 4), "1", "never 0")

    def test_jobs_per_slot_is_the_cores_shared_out(self):
        self.assertEqual(self.slots("auto", 16, 32, "jobs"), "6", "c9gd.4xlarge: 3 slots, measured")
        self.assertEqual(self.slots("auto", 8, 32, "jobs"), "4", "m9gd.2xlarge: 2 slots")
        self.assertEqual(self.slots("auto", 2, 4, "jobs"), "2", "never under 2")
        self.assertEqual(self.slots("1", 16, 32, "jobs"), "16", "a lone slot keeps every core")
        self.assertEqual(self.slots("8", 16, 32, "jobs"), "2", "never under 2")

    def test_a_number_is_used_as_it_is(self):
        self.assertEqual(self.slots("2", 16, 32), "2")
        self.assertEqual(self.slots("x", 16, 32), "exit 1")
        self.assertEqual(self.slots("0", 16, 32), "exit 1")


class Swap(unittest.TestCase):
    """shared-box.sh ensure-swap with stub sudo, findmnt, fallocate, mkswap, swapon and sysctl."""

    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.work, self.rj = os.path.join(self.tmp, "work"), os.path.join(self.tmp, "work/rjust")
        os.makedirs(self.rj)
        self.calls, self.active = os.path.join(self.tmp, "calls"), os.path.join(self.tmp, "active")
        log = f'echo "$(basename "$0") $*" >>{self.calls}'
        self.path = stub_bin(self.tmp, {
            "sudo": 'exec "$@"',
            # /work is on its own disk unless STUB_ROOT_DISK is set
            "findmnt": 'if [ -n "${STUB_ROOT_DISK:-}" ] || [ "${@: -1}" = / ]; then echo /dev/root; else echo /dev/nvme1n1; fi',
            "fallocate": f'{log}; truncate -s "$2" "$3"',
            "mkswap": log,
            "swapon": f'{log}; if [ "$1" = --show=NAME ]; then cat {self.active} 2>/dev/null; '
                      f'elif [ -n "${{STUB_SWAPON_FAILS:-}}" ]; then echo "swapon: Invalid argument" >&2; exit 1; '
                      f'else echo "$1" >>{self.active}; fi',
            "sysctl": log,
            "dd": f'{log}; for a; do case $a in of=*) truncate -s 1G "${{a#of=}}" ;; esac; done',
        })

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def ensure(self, **env):
        e = dict(os.environ, PATH=self.path + ":" + os.environ["PATH"], HOME=self.tmp,
                 RJUST_BOX_RJ_ROOT=self.rj, RJUST_BOX_SWAP_FILE=os.path.join(self.work, "swapfile"),
                 RJUST_SWAP_GB="1", RJUST_BOX_FSTAB=os.path.join(self.tmp, "fstab"),
                 RJUST_BOX_SWAP_SYSCTL=os.path.join(self.tmp, "sysctl.conf"), **env)
        r = subprocess.run(["bash", os.path.join(REPO, "scripts/crabbox/shared-box.sh"), "ensure-swap"],
                           env=e, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stderr

    def calls_of(self, name):
        try:
            with open(self.calls) as f:
                return [c for c in f.read().splitlines() if c.startswith(name + " ")]
        except FileNotFoundError:
            return []

    def test_turns_swap_on_once_and_is_idempotent(self):
        out = self.ensure()
        self.assertIn("swap on: 1G", out)
        swapfile = os.path.join(self.work, "swapfile")
        self.assertEqual(os.path.getsize(swapfile), 1 << 30)
        self.assertEqual(os.stat(swapfile).st_mode & 0o777, 0o600)
        with open(os.path.join(self.tmp, "fstab")) as f:
            self.assertEqual(f.read(), f"{swapfile} none swap sw,nofail 0 0\n")
        with open(os.path.join(self.tmp, "sysctl.conf")) as f:
            self.assertEqual(f.read(), "vm.swappiness=10\n")
        self.assertEqual(self.calls_of("sysctl"), ["sysctl -q vm.swappiness=10"])
        # Already on: nothing is written again (every rjust prepare runs this).
        self.ensure()
        self.assertEqual(len(self.calls_of("fallocate")), 1)
        self.assertEqual(len(self.calls_of("mkswap")), 1)
        # A reboot: the file is there, swap is off. It is reused (no new allocation), and fstab keeps one line.
        os.remove(self.active)
        self.ensure()
        self.assertEqual(len(self.calls_of("fallocate")), 1, "the existing file is reused")
        self.assertEqual(len(self.calls_of("mkswap")), 2)
        with open(os.path.join(self.tmp, "fstab")) as f:
            self.assertEqual(len(f.read().splitlines()), 1)

    def test_a_failing_write_never_fails_the_recipe_or_leaves_the_file(self):
        # dd hitting a full disk, after fallocate was refused: a warning, exit 0, no partial file.
        self.path = stub_bin(self.tmp, {"fallocate": "exit 1", "dd": f'echo "dd $*" >>{self.calls}; '
                                        'echo "dd: error writing: No space left on device" >&2; exit 1'})
        out = self.ensure()
        self.assertIn("could not turn on swap", out)
        self.assertIn("No space left on device", out)
        self.assertFalse(os.path.exists(os.path.join(self.work, "swapfile")))
        self.assertIn("no swap on this box", self.ensure())
        self.assertEqual(len(self.calls_of("dd")), 1, "not retried")

    def test_never_on_the_root_volume(self):
        self.ensure(STUB_ROOT_DISK="1")
        self.assertEqual(self.calls_of("fallocate") + self.calls_of("mkswap"), [])
        self.assertFalse(os.path.exists(os.path.join(self.work, "swapfile")))

    def test_a_box_that_refuses_swap_is_warned_about_and_not_retried(self):
        out = self.ensure(STUB_SWAPON_FAILS="1")
        self.assertIn("could not turn on swap", out)
        self.assertFalse(os.path.exists(os.path.join(self.work, "swapfile")), "no 16 GB file left behind")
        self.assertEqual(len(self.calls_of("dd")), 1, "dd is the fallback when fallocate's file is refused")
        self.assertTrue(os.path.exists(os.path.join(self.rj, "swap-failed")))
        out = self.ensure(STUB_SWAPON_FAILS="1")
        self.assertIn("no swap on this box", out)
        self.assertEqual(len(self.calls_of("dd")), 1, "not written again on every recipe")


if __name__ == "__main__":
    unittest.main()

#!/usr/bin/env python3
"""The pure core of scripts/ci/v8_patch_cadence.py. Run: python3 -I scripts/ci/v8_patch_cadence.test.py -v

Nothing here reaches crates.io: the network edge (`_get`) is replaced by fixtures.
"""

import importlib.util
import http.client
import os
import sys
import tempfile
import unittest
from datetime import date
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("v8_patch_cadence", os.path.join(HERE, "v8_patch_cadence.py"))
cad = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = cad  # dataclasses resolve string annotations through it
spec.loader.exec_module(cad)

R = cad.Release
D = date.fromisoformat

# The chain as it is on main today: deno_core -> deno_v8 facade -> v8, plus the
# quickjs backend the facade can take, which Cargo locks even though it is off.
LOCK_FACADE = """
version = 4

[[package]]
name = "deno_core"
version = "0.413.0"
dependencies = ["anyhow", "deno_v8", "serde_v8"]

[[package]]
name = "deno_v8"
version = "0.5.0"
dependencies = ["v8", "v8x"]

[[package]]
name = "v8"
version = "150.4.0"

[[package]]
name = "v8x"
version = "149.4.0-rc.4"
"""

# The shape before the facade (deno_core <= 0.409), with two v8 versions locked so
# the dependency entry carries a version.
LOCK_DIRECT_AMBIGUOUS = """
[[package]]
name = "deno_core"
version = "0.409.0"
dependencies = ["v8 150.2.0"]

[[package]]
name = "v8"
version = "150.2.0"

[[package]]
name = "v8"
version = "130.0.0"
"""

PINNED = cad.Pinned(deno_core="0.413.0", v8="150.4.0", deno_v8="0.5.0")
TODAY = D("2026-12-16")


class VersionTest(unittest.TestCase):
    def test_parse_version(self):
        self.assertEqual(cad.parse_version("150.4.0"), (150, 4, 0))
        self.assertIsNone(cad.parse_version("149.4.0-rc.4"))
        self.assertIsNone(cad.parse_version("150.4"))
        self.assertIsNone(cad.parse_version("x.y.z"))

    def test_caret_above_zero_holds_the_major(self):
        self.assertTrue(cad.req_allows("^150.4.0", (150, 9, 0)))
        self.assertFalse(cad.req_allows("^150.4.0", (150, 3, 0)))
        self.assertFalse(cad.req_allows("^150.4.0", (151, 0, 0)))
        self.assertTrue(cad.req_allows("150.4", (150, 4, 1)))  # bare means caret

    def test_caret_below_one_holds_the_minor(self):
        self.assertTrue(cad.req_allows("^0.6.0", (0, 6, 3)))
        self.assertFalse(cad.req_allows("^0.6.0", (0, 7, 0)))
        self.assertFalse(cad.req_allows("^0.0.3", (0, 0, 4)))

    def test_exact_and_tilde(self):
        self.assertTrue(cad.req_allows("=1.2.3", (1, 2, 3)))
        self.assertFalse(cad.req_allows("=1.2.3", (1, 2, 4)))
        self.assertTrue(cad.req_allows("~1.2.3", (1, 2, 9)))
        self.assertFalse(cad.req_allows("~1.2.3", (1, 3, 0)))
        self.assertFalse(cad.req_allows(">=1, <2", (1, 5, 0)))  # unsupported: never a match

    def test_req_major(self):
        self.assertEqual(cad.req_major("^158.0.0"), 158)
        self.assertEqual(cad.req_major("=149.4"), 149)


class LockfileTest(unittest.TestCase):
    def test_chain_through_the_facade(self):
        self.assertEqual(cad.pinned_chain(LOCK_FACADE), PINNED)

    def test_chain_direct_with_an_ambiguous_v8(self):
        self.assertEqual(cad.pinned_chain(LOCK_DIRECT_AMBIGUOUS), cad.Pinned("0.409.0", "150.2.0", None))

    def test_no_deno_core_is_an_error(self):
        with self.assertRaisesRegex(ValueError, "one `deno_core`"):
            cad.pinned_chain('[[package]]\nname = "v8"\nversion = "150.4.0"\n')

    def test_an_engine_without_v8_is_an_error(self):
        lock = LOCK_FACADE.replace('dependencies = ["v8", "v8x"]', 'dependencies = ["v8x"]')
        with self.assertRaisesRegex(ValueError, "does not depend on `v8`"):
            cad.pinned_chain(lock)

    def test_the_repo_lockfile_parses(self):
        lock = os.path.join(HERE, "..", "..", "Cargo.lock")
        with open(lock) as f:
            pinned = cad.pinned_chain(f.read())
        self.assertIsNotNone(cad.parse_version(pinned.v8), pinned)


class DecideTest(unittest.TestCase):
    def test_nothing_newer_is_current(self):
        v = cad.decide(PINNED, [R("150.4.0", D("2026-07-26"))], [R("0.413.0", D("2026-10-21"))], TODAY)
        self.assertEqual(v.status, "current")
        self.assertFalse(v.overdue)
        self.assertEqual(v.clocks, [])

    def test_lockfile_clock_starts_at_the_first_newer_patch(self):
        v8 = [R("150.4.0", D("2026-12-01")), R("150.5.0", D("2026-12-05")), R("150.6.0", D("2026-12-10"))]
        v = cad.decide(PINNED, v8, [], TODAY)
        (c,) = v.clocks
        self.assertEqual((c.path, c.first.version, c.newest.version, c.days_open), ("lockfile", "150.5.0", "150.6.0", 11))
        self.assertEqual(c.due, D("2026-12-19"))
        self.assertEqual(v.status, "due")

    def test_the_window_is_inclusive_of_day_fourteen(self):
        v8 = [R("150.5.0", D("2026-12-02"))]
        self.assertFalse(cad.decide(PINNED, v8, [], TODAY).overdue)  # 14 days
        self.assertTrue(cad.decide(PINNED, v8, [], D("2026-12-17")).overdue)  # 15 days

    def test_a_deno_core_that_moves_the_v8_major_starts_a_clock(self):
        cores = [R("0.413.0", D("2026-10-21")), R("0.414.0", D("2026-12-07"), v8_major=158)]
        v = cad.decide(PINNED, [R("158.0.0", D("2026-12-02"))], cores, TODAY)
        (c,) = v.clocks
        self.assertEqual((c.path, c.first.version, c.days_open, c.due), ("deno_core", "0.414.0", 9, D("2026-12-21")))
        self.assertIsNone(v.upstream_unreachable)

    def test_a_deno_core_on_the_same_v8_starts_no_clock(self):
        cores = [R("0.414.0", D("2026-11-01"), v8_major=150), R("0.415.0", D("2026-11-02"), v8_major=None)]
        self.assertEqual(cad.decide(PINNED, [], cores, TODAY).clocks, [])

    def test_yanked_and_prerelease_versions_start_no_clock(self):
        v8 = [R("150.5.0", D("2026-11-01"), yanked=True), R("150.6.0-rc.1", D("2026-11-01"))]
        cores = [R("0.414.0", D("2026-11-01"), yanked=True, v8_major=158)]
        self.assertEqual(cad.decide(PINNED, v8, cores, TODAY).status, "current")

    def test_a_major_no_deno_core_takes_is_exposure_not_a_clock(self):
        v8 = [R("150.4.0", D("2026-07-26")), R("152.0.0", D("2026-08-01")), R("152.2.0", D("2026-08-20"))]
        v = cad.decide(PINNED, v8, [R("0.413.0", D("2026-10-21"))], TODAY)
        self.assertEqual(v.status, "current")
        self.assertEqual(v.upstream_unreachable.version, "152.0.0")
        self.assertEqual(v.newest_v8.version, "152.2.0")
        self.assertIn("Upstream exposure", cad.render(v))

    def test_the_older_clock_decides(self):
        v8 = [R("150.5.0", D("2026-11-20"))]  # 26 days: past
        cores = [R("0.414.0", D("2026-12-10"), v8_major=158)]  # 6 days: within
        v = cad.decide(PINNED, v8, cores, TODAY)
        self.assertEqual([c.overdue for c in v.clocks], [True, False])
        self.assertEqual(v.status, "overdue")
        report = cad.render(v)
        self.assertIn("**PAST POLICY**", report)
        self.assertIn("cargo update -p v8 --precise 150.5.0", report)
        self.assertEqual(cad.to_json(v)["status"], "overdue")

    def test_unparseable_pins_are_an_error(self):
        with self.assertRaises(ValueError):
            cad.decide(cad.Pinned("0.413.0", "150.4.0-rc.1"), [], [], TODAY)


def fake_get(responses):
    def get(path):
        if path not in responses:
            raise AssertionError(f"unexpected request: {path}")
        return responses[path]
    return get


def deps(**reqs):
    return {"dependencies": [{"crate_id": k, "req": v, "kind": "normal"} for k, v in reqs.items()]}


def versions(*rows, next_page=None):
    return {
        "versions": [{"num": n, "created_at": f"{d}T10:00:00.000000Z", "yanked": False} for n, d in rows],
        "meta": {"next_page": next_page},
    }


class EdgeTest(unittest.TestCase):
    def test_v8_major_resolves_through_the_newest_matching_facade(self):
        facades = [R("0.5.0", D("2026-10-21")), R("0.6.0", D("2026-12-07")), R("0.6.1", D("2026-12-09")), R("0.7.0", D("2026-12-12"))]
        get = fake_get({
            "deno_core/0.414.0/dependencies": deps(deno_v8="^0.6.0"),
            "deno_v8/0.6.1/dependencies": deps(v8="^158.1.0"),
        })
        with mock.patch.object(cad, "_get", get):
            self.assertEqual(cad.resolve_v8_major("0.414.0", facades), 158)

    def test_v8_major_of_a_deno_core_without_the_facade(self):
        with mock.patch.object(cad, "_get", fake_get({"deno_core/0.409.0/dependencies": deps(v8="^150.2.0")})):
            self.assertEqual(cad.resolve_v8_major("0.409.0", []), 150)

    def test_releases_page_until_the_floor(self):
        get = fake_get({
            "v8/versions?per_page=100": versions(("158.0.0", "2026-12-02"), next_page="?per_page=100&seek=a"),
            "v8/versions?per_page=100&seek=a": versions(("150.4.0", "2026-07-26"), next_page="?per_page=100&seek=b"),
        })
        with mock.patch.object(cad, "_get", get):
            got = cad.fetch_releases("v8", "150.4.0")
        self.assertEqual([r.version for r in got], ["158.0.0", "150.4.0"])
        self.assertEqual(got[0].published, D("2026-12-02"))

    def run_main(self, get, today):
        with tempfile.TemporaryDirectory() as d:
            lock = os.path.join(d, "Cargo.lock")
            summary = os.path.join(d, "summary.md")
            with open(lock, "w") as f:
                f.write(LOCK_FACADE)
            with mock.patch.object(cad, "_get", get), mock.patch("sys.stdout"), mock.patch("sys.stderr"):
                code = cad.main(["--lockfile", lock, "--today", today, "--summary", summary])
            report = Path(summary).read_text() if os.path.exists(summary) else ""
        return code, report

    def snapshot(self):
        """crates.io as it was on 2026-12-16, trimmed to what the decision reads."""
        return fake_get({
            "v8/versions?per_page=100": versions(("158.1.0", "2026-12-08"), ("158.0.0", "2026-12-02"), ("152.0.0", "2026-08-01"), ("150.4.0", "2026-07-26")),
            "deno_core/versions?per_page=100": versions(("0.414.0", "2026-12-07"), ("0.413.0", "2026-10-21")),
            "deno_v8/versions?per_page=100": versions(("0.6.0", "2026-12-07"), ("0.5.0", "2026-10-21")),
            "deno_core/0.414.0/dependencies": deps(deno_v8="^0.6.0", serde_v8="^0.323.0"),
            "deno_v8/0.6.0/dependencies": deps(v8="^158.0.0", v8x="=149.4.0-rc.4"),
        })

    def test_main_passes_inside_the_window_and_fails_past_it(self):
        code, report = self.run_main(self.snapshot(), "2026-12-16")
        self.assertEqual(code, 0)
        self.assertIn("due 2026-12-21", report)
        code, report = self.run_main(self.snapshot(), "2026-12-22")
        self.assertEqual(code, 3)
        self.assertIn("**PAST POLICY**", report)

    def test_main_reports_its_own_failure_as_two(self):
        def broken(path):
            raise OSError("crates.io unreachable")
        code, _ = self.run_main(broken, "2026-12-16")
        self.assertEqual(code, 2)

    def test_any_crash_is_the_checks_own_failure_never_a_breach(self):
        """A truncated body (IncompleteRead is no OSError) or a reshaped one (TypeError)."""
        def truncated(path):
            raise http.client.IncompleteRead(b"{")

        def reshaped(path):
            return {"versions": None, "meta": {}}

        for get in (truncated, reshaped):
            code, report = self.run_main(get, "2026-12-22")
            self.assertEqual(code, 2, get.__name__)
            self.assertEqual(report, "", get.__name__)


if __name__ == "__main__":
    unittest.main()

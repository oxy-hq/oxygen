"""Tests for compare.py: python3 scripts/load/compare.test.py"""

import importlib.util
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("compare", Path(__file__).with_name("compare.py"))
compare_mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(compare_mod)
compare = compare_mod.compare


def run(endpoints, profile="load", rate=10):
    return {"profile": profile, "rate": rate, "endpoints": endpoints}


def ep(p95, failed=0.0, shed=0.0):
    return {"count": 100, "p50": p95 / 2, "p95": p95, "p99": p95, "max": p95, "failed": failed, "shed": shed}


class Compare(unittest.TestCase):
    def test_same_numbers_pass(self):
        _, bad = compare(run({"a": ep(100)}), run({"a": ep(100)}))
        self.assertEqual(bad, [])

    def test_slower_by_both_margins_regresses(self):
        _, bad = compare(run({"a": ep(200)}), run({"a": ep(100)}))
        self.assertEqual(len(bad), 1)
        self.assertIn("p95 100 → 200", bad[0])

    def test_small_absolute_change_on_a_fast_endpoint_is_noise(self):
        # +100% but only +4 ms.
        _, bad = compare(run({"a": ep(8)}), run({"a": ep(4)}))
        self.assertEqual(bad, [])

    def test_small_relative_change_on_a_slow_endpoint_is_noise(self):
        # +30 ms but only +1%.
        _, bad = compare(run({"a": ep(3030)}), run({"a": ep(3000)}))
        self.assertEqual(bad, [])

    def test_from_zero_does_not_divide_by_zero(self):
        _, bad = compare(run({"a": ep(50)}), run({"a": ep(0)}))
        self.assertEqual(len(bad), 1)

    def test_failures_and_shedding_regress(self):
        _, bad = compare(run({"a": ep(100, failed=0.02)}), run({"a": ep(100)}))
        self.assertIn("failed", bad[0])
        _, bad = compare(run({"a": ep(100, shed=0.10)}), run({"a": ep(100)}))
        self.assertIn("shed", bad[0])

    def test_an_endpoint_the_run_never_reached_regresses(self):
        _, bad = compare(run({}), run({"a": ep(100)}))
        self.assertIn("not reached", bad[0])

    def test_a_new_endpoint_is_reported_not_failed(self):
        lines, bad = compare(run({"a": ep(100), "b": ep(5)}), run({"a": ep(100)}))
        self.assertEqual(bad, [])
        self.assertTrue(any("no baseline" in line for line in lines))

    def test_different_loads_are_not_comparable(self):
        with self.assertRaises(ValueError):
            compare(run({"a": ep(100)}, rate=20), run({"a": ep(100)}, rate=10))
        with self.assertRaises(ValueError):
            compare(run({"a": ep(100)}, profile="stress"), run({"a": ep(100)}))


if __name__ == "__main__":
    unittest.main()

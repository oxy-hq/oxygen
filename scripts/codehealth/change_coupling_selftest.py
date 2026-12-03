#!/usr/bin/env python3
"""Self-test for change_coupling.py: the crate path rule and the coupling arithmetic, on fixed rows."""
import importlib.util, pathlib, unittest

spec = importlib.util.spec_from_file_location("cc", pathlib.Path(__file__).with_name("change_coupling.py"))
cc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cc)


class CrateOf(unittest.TestCase):
    def test_plain_and_grouped_folders(self):
        self.assertEqual(cc.crate_of("crates/server/src/main.rs"), "crates/server")
        self.assertEqual(cc.crate_of("crates/agentic/runtime/src/lib.rs"), "crates/agentic/runtime")
        self.assertEqual(cc.crate_of("crates/integration/looker/Cargo.toml"), "crates/integration/looker")

    def test_outside_crates_is_none(self):
        self.assertIsNone(cc.crate_of("web-app/src/main.tsx"))
        self.assertIsNone(cc.crate_of("Cargo.lock"))
        self.assertIsNone(cc.crate_of("crates/README.md"))


class Analyse(unittest.TestCase):
    LIVE = {"crates/a": "a", "crates/b": "b", "crates/c": "c"}

    def rows(self, *sets):
        return [("sha", "feat", "s", set(s)) for s in sets]

    def test_degree_is_shared_over_mean_revisions(self):
        # a: 4 PRs, b: 2 PRs, together 2 -> degree 2 / 3
        rows = self.rows({"crates/a", "crates/b"}, {"crates/a", "crates/b"}, {"crates/a"}, {"crates/a"})
        pairs, revs, dropped = cc.analyse(rows, self.LIVE, max_crates=8, min_shared=1, min_revs=1)
        self.assertEqual(dropped, 0)
        self.assertEqual(revs["crates/a"], 4)
        (deg, n, a, b), = pairs
        self.assertEqual((n, a, b), (2, "crates/a", "crates/b"))
        self.assertAlmostEqual(deg, 2 / 3)

    def test_wide_prs_are_dropped_and_dead_crates_ignored(self):
        rows = self.rows({"crates/a", "crates/b", "crates/c"}, {"crates/a", "crates/gone"})
        pairs, revs, dropped = cc.analyse(rows, self.LIVE, max_crates=2, min_shared=1, min_revs=1)
        self.assertEqual(dropped, 1)            # three live crates > max 2
        self.assertEqual(revs["crates/a"], 1)   # the second PR counts, crates/gone does not
        self.assertEqual(pairs, [])

    def test_thresholds(self):
        rows = self.rows({"crates/a", "crates/b"})
        self.assertEqual(cc.analyse(rows, self.LIVE, 8, min_shared=2, min_revs=1)[0], [])
        self.assertEqual(cc.analyse(rows, self.LIVE, 8, min_shared=1, min_revs=2)[0], [])


if __name__ == "__main__":
    unittest.main()

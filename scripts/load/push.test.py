#!/usr/bin/env python3
"""Tests for push.py: python3 scripts/load/push.test.py"""

import importlib.util
import json
import os
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("push", os.path.join(HERE, "push.py"))
push = importlib.util.module_from_spec(spec)
spec.loader.exec_module(push)

RUN = {
    "at": "2026-12-10T02:17:00.000Z",
    "profile": "load",
    "rate": 25,
    "iterations": 8624,
    "dropped_iterations": 0,
    "endpoints": {
        "home:orgs": {"count": 10948, "p50": 2.2, "p95": 2.9, "p99": 3.5, "failed": 0, "shed": 0, "budget": 250},
        "setup:x": {"count": 1, "p50": 1, "p95": 1, "p99": 1, "failed": 0, "shed": 0, "budget": None},
    },
}
ENV = {"LOAD_ENV": "ci-arm64-8x", "LOAD_EVENT": "schedule", "LOAD_REF": "main", "LOAD_SHA": "2d4b008", "LOAD_IMAGE": 'a"b'}
TS = "1796869020000"


class Lines(unittest.TestCase):
    def setUp(self):
        self.lines = push.lines(RUN, ENV)

    def test_every_endpoint_metric_and_run_metric_once(self):
        names = [line.split("{")[0] for line in self.lines]
        self.assertEqual(names.count("oxy_load_p95_ms"), 2)
        self.assertEqual(names.count("oxy_load_iterations"), 1)
        self.assertEqual(names.count("oxy_load_dropped_iterations"), 1)

    def test_a_missing_budget_is_left_out_not_sent_as_zero(self):
        budgets = [l for l in self.lines if l.startswith("oxy_load_budget_ms")]
        self.assertEqual(len(budgets), 1)
        self.assertIn('endpoint="home:orgs"', budgets[0])

    def test_stamped_with_the_runs_own_time(self):
        self.assertTrue(all(l.endswith(" " + TS) for l in self.lines))

    def test_labels_are_the_dashboards_contract(self):
        p95 = next(l for l in self.lines if l.startswith('oxy_load_p95_ms{endpoint="home:orgs"'))
        self.assertEqual(
            p95,
            'oxy_load_p95_ms{endpoint="home:orgs",profile="load",rate="25",env="ci-arm64-8x",'
            'event="schedule",ref="main",sha="2d4b008",image="a\\"b"} 2.9 ' + TS,
        )

    def test_an_unset_label_is_sent_empty(self):
        line = push.lines(RUN, {})[0]
        self.assertIn('ref=""', line)


class Main(unittest.TestCase):
    def file(self, content):
        f = tempfile.NamedTemporaryFile("w", suffix=".json", delete=False)
        f.write(content)
        f.close()
        self.addCleanup(os.unlink, f.name)
        return f.name

    def test_unreadable_summary_is_2(self):
        self.assertEqual(push.main([self.file("{not json")]), 2)
        self.assertEqual(push.main([self.file("{}")]), 2)

    def test_unreachable_store_is_1(self):
        self.assertEqual(push.main([self.file(json.dumps(RUN)), "--url", "http://127.0.0.1:9/x"]), 1)

    def test_sends_the_lines_to_the_store(self):
        got = {}

        class Store(BaseHTTPRequestHandler):
            def do_POST(self):
                got["body"] = self.rfile.read(int(self.headers["content-length"])).decode()
                self.send_response(204)
                self.end_headers()

            def log_message(self, *a):
                pass

        server = HTTPServer(("127.0.0.1", 0), Store)
        threading.Thread(target=server.handle_request, daemon=True).start()
        url = f"http://127.0.0.1:{server.server_port}/api/v1/import/prometheus"
        self.assertEqual(push.main([self.file(json.dumps(RUN)), "--url", url]), 0)
        server.server_close()
        self.assertEqual(got["body"].strip().split("\n"), push.lines(RUN, os.environ))


if __name__ == "__main__":
    unittest.main()

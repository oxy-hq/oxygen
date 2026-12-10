#!/usr/bin/env python3
"""Send one load run's summary to the load-results store, for the trend dashboard.

    python3 scripts/load/push.py run.json --url http://vmsingle-load.metrics.svc:8428/api/v1/import/prometheus
    python3 scripts/load/push.py run.json            # print what would be sent

One sample per endpoint per metric, stamped with the run's own time (`at` in run.json),
so a night's run is one point on the dashboard. The store is VictoriaMetrics in the
oxy-ci cluster (oxy-hq/infrastructure, terraform-arc/metrics.tf, `vmsingle-load`), and
the dashboard is "Oxy load tests" at https://grafana-ci.ops.oxy.tech. The names and
labels below are that dashboard's contract: change them in both places, in the same
pair of PRs.

Labels come from the environment the workflow sets (LOAD_ENV, LOAD_EVENT, LOAD_REF,
LOAD_SHA, LOAD_IMAGE); a missing one is sent empty rather than guessed. The workflow
sends `ref="main"` for main's own runs only, which the dashboard shows by default; the
label is a convention, since anything in the CI VPC can write to the store.

Exit 0 when sent or printed, 1 when the store refused or could not be reached, 2 on a
summary it cannot read. The workflow never fails a run on 1: the numbers are also in
the run's artifact.
"""

import json
import os
import sys
import urllib.error
import urllib.request
from datetime import datetime

ENDPOINT_METRICS = {
    "oxy_load_p50_ms": "p50",
    "oxy_load_p95_ms": "p95",
    "oxy_load_p99_ms": "p99",
    "oxy_load_budget_ms": "budget",
    "oxy_load_failed_ratio": "failed",
    "oxy_load_shed_ratio": "shed",
    "oxy_load_requests": "count",
}
RUN_METRICS = {
    "oxy_load_iterations": "iterations",
    "oxy_load_dropped_iterations": "dropped_iterations",
}
ENV_LABELS = {
    "env": "LOAD_ENV",
    "event": "LOAD_EVENT",
    "ref": "LOAD_REF",
    "sha": "LOAD_SHA",
    "image": "LOAD_IMAGE",
}


def escape(value):
    return str(value).replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n")


def labels(pairs):
    return "{" + ",".join(f'{k}="{escape(v)}"' for k, v in pairs) + "}"


def sample(name, pairs, value, ts_ms):
    return f"{name}{labels(pairs)} {value} {ts_ms}"


def run_labels(run, env):
    pairs = [("profile", run["profile"]), ("rate", run["rate"])]
    return pairs + [(label, env.get(var, "")) for label, var in ENV_LABELS.items()]


def lines(run, env):
    """Prometheus exposition lines for one run. A value the run lacks is left out."""
    ts_ms = int(datetime.fromisoformat(run["at"].replace("Z", "+00:00")).timestamp() * 1000)
    common = run_labels(run, env)
    out = [
        sample(name, common, run[key], ts_ms)
        for name, key in RUN_METRICS.items()
        if run.get(key) is not None
    ]
    for endpoint, row in sorted(run.get("endpoints", {}).items()):
        pairs = [("endpoint", endpoint)] + common
        out += [
            sample(name, pairs, row[key], ts_ms)
            for name, key in ENDPOINT_METRICS.items()
            if row.get(key) is not None
        ]
    return out


def send(url, body, timeout=10):
    req = urllib.request.Request(url, data=body.encode(), method="POST")
    req.add_header("content-type", "text/plain")
    with urllib.request.urlopen(req, timeout=timeout) as res:  # noqa: S310 -- fixed CI URL
        return res.status


def main(argv):
    if len(argv) not in (1, 3) or (len(argv) == 3 and argv[1] != "--url"):
        print("usage: push.py run.json [--url <import url>]", file=sys.stderr)
        return 2
    try:
        with open(argv[0]) as f:
            body = "\n".join(lines(json.load(f), os.environ)) + "\n"
    except (OSError, ValueError, KeyError) as e:
        print(f"cannot read {argv[0]}: {e}", file=sys.stderr)
        return 2
    if len(argv) == 1:
        sys.stdout.write(body)
        return 0
    try:
        status = send(argv[2], body)
    except (urllib.error.URLError, OSError) as e:
        print(f"the store did not take the run: {e}", file=sys.stderr)
        return 1
    print(f"sent {body.count(chr(10))} samples ({status})")
    return 0 if 200 <= status < 300 else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

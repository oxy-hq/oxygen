#!/usr/bin/env bash
# Runs on the laptop and touches no box: scripts/crabbox/box-agent.test.sh
#
# Tests box-agent.py against a fake /proc tree: the snapshot fields, CPU percentages computed from two reads
# (the test changes the fake files between them), kernel threads left out, a process that exits between the
# reads dropped, command-line redaction, the parent (ppid) values, the peer check, and the HTTP endpoints
# including gzip. Needs python3 only.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/box-agent.XXXXXX")
trap 'rm -rf "$work"' EXIT
AGENT=$here/box-agent.py WORK=$work python3 -I - <<'PY'
import gzip, http.client, importlib.util, json, os, shutil, sys, threading, time

spec = importlib.util.spec_from_file_location("box_agent", os.environ["AGENT"])
agent = importlib.util.module_from_spec(spec)
spec.loader.exec_module(agent)

proc = os.path.join(os.environ["WORK"], "proc")
fails = 0

def check(name, expected, actual):
    global fails
    if expected == actual:
        print("ok   " + name)
    else:
        print("FAIL %s: expected %r, got %r" % (name, expected, actual))
        fails += 1

def write(path, text):
    full = os.path.join(proc, path)
    os.makedirs(os.path.dirname(full), exist_ok=True)
    with open(full, "w") as f:
        f.write(text)

def stat_line(pid, comm, state, ppid, ticks, threads, start):
    # fields 3.. of /proc/<pid>/stat; utime is field 14, stime 15, num_threads 20, starttime 22
    rest = [state, ppid, 0, 0, 0, 0, 0, 0, 0, 0, 0, ticks, 0, 0, 0, 0, 0, threads, 0, start, 0, 0]
    return "%d (%s) %s\n" % (pid, comm, " ".join(str(x) for x in rest))

def process(pid, comm, ppid, ticks, cmdline, uid=0, rss_kb=2048, state="S", threads=1, start=500):
    write("%d/stat" % pid, stat_line(pid, comm, state, ppid, ticks, threads, start))
    write("%d/status" % pid, "Name:\t%s\nUid:\t%d\t%d\t%d\t%d\nVmRSS:\t%d kB\n" % (comm, uid, uid, uid, uid, rss_kb))
    write("%d/comm" % pid, comm + "\n")
    with open(os.path.join(proc, str(pid), "cmdline"), "wb") as f:
        f.write(cmdline.replace(" ", "\0").encode() + (b"\0" if cmdline else b""))

def host(cpu_line):
    write("stat", cpu_line + "\ncpu0 0 0 0 0 0 0 0 0\ncpu1 0 0 0 0 0 0 0 0\nbtime 1700000000\n")

def build(second):
    """First read (second=False) or what the files hold by the second read."""
    if not second:
        host("cpu  1000 0 500 8000 500 0 0 0")
        process(1, "systemd", 0, 100, "/sbin/init", start=10)
        process(2, "kthreadd", 0, 0, "", start=10)
        process(3, "rcu_gp", 2, 0, "", start=10)
        process(100, "bash", 1, 50, "bash -l", uid=4242, start=20)
        process(200, "rustc", 100, 1000, "rustc --crate-name oxy_server", rss_kb=1048576, state="R", threads=4, start=30)
        process(300, "curl", 100, 10,
                "curl --token abc123 --password=hunter2 -H Authorization: Bearer xyz.789 "
                "https://alice:s3cret@example.com/x API_KEY=k1 --silent", start=40)
        process(400, "short", 100, 5, "short", start=50)  # exits before the second read
        process(500, "kworkerlike", 100, 0, "", start=60)  # empty command line: shown as [comm]
    else:
        host("cpu  1100 0 600 8100 600 0 0 0")  # busy 200 of 400 ticks: 50 %
        process(100, "bash", 1, 50, "bash -l", uid=4242, start=20)
        process(200, "rustc", 100, 1150, "rustc --crate-name oxy_server", rss_kb=1048576, state="R", threads=4, start=30)
        process(600, "late", 100, 0, "late", start=70)  # started after the first read
        for pid in (300, 400, 500):  # exited
            shutil.rmtree(os.path.join(proc, str(pid)), ignore_errors=True)

write("meminfo", "MemTotal: 16384 kB\nMemFree: 1 kB\nMemAvailable: 4096 kB\nSwapTotal: 2048 kB\nSwapFree: 1024 kB\n")
write("loadavg", "1.50 2.25 3.00 1/200 600\n")
write("uptime", "4320.55 8000.00\n")
# The same device appears under three paths, as in the service's own mount namespace (PrivateTmp); the
# directories are real and on one filesystem, so they share a device number.
disk_root = os.path.join(os.environ["WORK"], "disk")
os.makedirs(os.path.join(disk_root, "tmp"))
os.makedirs(os.path.join(disk_root, "var-tmp"))
write("mounts", "/dev/x %s ext4 rw 0 0\n/dev/x %s ext4 rw 0 0\n/dev/x %s ext4 rw 0 0\n"
      "tmpfs /run tmpfs rw 0 0\nsquashfs /snap/x squashfs ro 0 0\noverlay /var/lib/docker overlay rw 0 0\n"
      % (os.path.join(disk_root, "var-tmp"), disk_root, os.path.join(disk_root, "tmp")))

build(False)
ticks = {"n": 0}
def sleep(_):
    build(True)
def clock():
    ticks["n"] += 1
    return float(ticks["n"] - 1)  # the two reads are 1.0 s apart
snap = agent.take_snapshot(agent.Options(proc, 1.0, sleep, clock, lambda: 1700000100.5, 100))

check("version", 1, snap["version"])
check("capturedAt", "2023-11-14T22:15:00.500Z", snap["capturedAt"])
check("sampleSeconds", 1.0, snap["sampleSeconds"])
h = snap["host"]
check("host cpuCount", 2, h["cpuCount"])
check("host cpuPercent", 50.0, h["cpuPercent"])
check("host load", [1.5, 2.25, 3.0], h["load"])
check("host uptime", 4320, h["uptimeSeconds"])
check("host memory", {"totalBytes": 16384 * 1024, "availableBytes": 4096 * 1024}, h["memory"])
check("host swap", {"totalBytes": 2048 * 1024, "freeBytes": 1024 * 1024}, h["swap"])
check("host disks: real filesystems only, one per device", [disk_root], [d["mount"] for d in h["disks"]])
check("host disks: sizes", True, h["disks"][0]["totalBytes"] > 0 and 0 <= h["disks"][0]["usedBytes"] <= h["disks"][0]["totalBytes"])
check("host hostname", True, bool(h["hostname"]))

by_pid = {p["pid"]: p for p in snap["processes"]}
check("kernel threads, exited and new processes dropped", [1, 100, 200], sorted(by_pid))
rustc, bash = by_pid[200], by_pid[100]
check("rustc cpuPercent (150 ticks in 1 s)", 150.0, rustc["cpuPercent"])
check("idle process cpuPercent", 0.0, bash["cpuPercent"])
check("rustc ppid", 100, rustc["ppid"])
check("bash ppid", 1, bash["ppid"])
check("rustc fields", ("R", 4, 1048576 * 1024, "rustc", "rustc --crate-name oxy_server"),
      (rustc["state"], rustc["threads"], rustc["rssBytes"], rustc["command"], rustc["args"]))
check("startedAt from boot time and start ticks", "2023-11-14T22:13:20.300Z", rustc["startedAt"])  # 1700000000 + 30/100 s
check("unknown uid falls back to the number", "4242", bash["user"])

# Redaction and the empty command line, on the second sample's full list: run again with those processes kept.
build(False)
def keep(_):
    build(True)
    process(300, "curl", 100, 10,
            "curl --token abc123 --password=hunter2 -H Authorization: Bearer xyz.789 "
            "https://alice:s3cret@example.com/x API_KEY=k1 --silent", start=40)
    process(500, "kworkerlike", 100, 0, "", start=60)
ticks["n"] = 0
snap = agent.take_snapshot(agent.Options(proc, 1.0, keep, clock, lambda: 1700000100.5, 100))
by_pid = {p["pid"]: p for p in snap["processes"]}
args = by_pid[300]["args"]
for secret in ("abc123", "hunter2", "xyz.789", "s3cret", "k1 "):
    check("redacted: " + secret.strip(), False, secret in args + " ")
check("redaction keeps the rest", "curl --token *** --password=*** -H Authorization: Bearer *** https://alice:***@example.com/x API_KEY=*** --silent", args)
check("empty command line", "[kworkerlike]", by_pid[500]["args"])

# A long command line goes through the agent: cut to 1024 characters, and a 200 KB word with no spaces is quick.
def long_args(_):
    build(True)
    process(700, "long", 100, 0, "long " + "a" * 5000, start=80)
    process(701, "huge", 100, 0, "huge " + "token" * 40000, start=81)
build(False)
process(700, "long", 100, 0, "long", start=80)
process(701, "huge", 100, 0, "huge", start=81)
started = time.monotonic()
snap = agent.take_snapshot(agent.Options(proc, 1.0, long_args, clock, lambda: 1700000100.5, 100))
elapsed = time.monotonic() - started
by_pid = {p["pid"]: p for p in snap["processes"]}
check("args returned cut to at most 1024 characters", True, 0 < len(by_pid[700]["args"]) <= 1024)
check("huge args also cut", True, 0 < len(by_pid[701]["args"]) <= 1024)
check("200 KB argument without spaces finishes in under 1 s", True, elapsed < 1.0)

# Peer check.
for address, allowed in (("127.0.0.1", True), ("100.64.0.1", True), ("100.127.255.254", True), ("100.128.0.1", False),
                         ("10.0.0.5", False), ("8.8.8.8", False), ("not-an-address", False)):
    check("peer " + address, allowed, agent.peer_allowed(address))

# HTTP endpoints on loopback, with a fake /proc whose second read finds the same files.
build(False)
server = agent.make_server("127.0.0.1", 0, agent.Options(proc, 0.0, time.sleep, time.monotonic, time.time, 100))
threading.Thread(target=server.serve_forever, daemon=True).start()
def get(path, headers=None):
    conn = http.client.HTTPConnection("127.0.0.1", server.server_address[1], timeout=10)
    conn.request("GET", path, headers=headers or {})
    r = conn.getresponse()
    return r.status, r.getheader("Content-Encoding"), r.read()
check("healthz", (200, None, b"ok"), get("/healthz"))
status, encoding, body = get("/v1/snapshot")
check("snapshot status and no gzip by default", (200, None), (status, encoding))
check("snapshot is JSON version 1", 1, json.loads(body)["version"])
status, encoding, body = get("/v1/snapshot", {"Accept-Encoding": "gzip"})
check("gzip when accepted", (200, "gzip", 1), (status, encoding, json.loads(gzip.decompress(body))["version"]))
check("unknown path", 404, get("/nope")[0])
server.shutdown()

print("%d failed" % fails if fails else "all passed")
sys.exit(1 if fails else 0)
PY

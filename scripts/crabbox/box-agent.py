#!/usr/bin/env python3
"""Process agent for a Crabbox box: answers GET /v1/snapshot with the box's CPU, memory, disks and processes.

Runs on the box as crabbox-box-agent.service (setup-box.sh installs it). Standard library only. Work happens
only when a request arrives: read /proc, wait one interval, read it again, compute rates. Concurrent requests
share one sample, and a finished snapshot is reused for one second. Nothing is stored.

Environment, for tests: CRABBOX_AGENT_PROC (the /proc root, default /proc), CRABBOX_AGENT_PORT (default 9910),
CRABBOX_AGENT_INTERVAL (seconds between the two reads, default 1.0).
The format is documented in scripts/crabbox/README.md ("Live process agent"); ferret's Crabbox page reads it.
"""
import gzip
import ipaddress
import json
import os
import pwd
import re
import socket
import threading
import time
from dataclasses import dataclass, field
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

VERSION = 1
ALLOWED_NETWORKS = [ipaddress.ip_network("100.64.0.0/10"), ipaddress.ip_network("127.0.0.0/8")]
REAL_FILESYSTEMS = {"ext2", "ext3", "ext4", "xfs", "btrfs", "zfs", "f2fs", "vfat", "exfat", "ntfs", "ntfs3"}
ARGS_LIMIT = 1024

# Command-line redaction, best effort. KEY matches the names that usually carry a secret.
KEY = r"(?:token|password|passwd|secret|api[-_]?key|authorization)"
REDACTIONS = [
    # --token=value, NAME=value, API_KEY=value
    (re.compile(r"([\w.-]{0,64}" + KEY + r"[\w.-]{0,64}=)\S+", re.I), r"\1***"),
    # --token value, -password value (not when the next word is another option)
    (re.compile(r"(\s--?[\w.-]{0,64}" + KEY + r"[\w.-]{0,64}\s+)(?!-)\S+", re.I), r"\1***"),
    # Authorization: <scheme> <value>, and any Bearer <value>
    (re.compile(r"(authorization:\s*\w+\s+)\S+", re.I), r"\1***"),
    (re.compile(r"(bearer\s+)\S+", re.I), r"\1***"),
    # scheme://user:password@host
    (re.compile(r"([a-z][a-z0-9+.-]*://[^\s:/@]+:)[^\s@/]+(@)", re.I), r"\1***\2"),
]


def redact(text):
    for pattern, replacement in REDACTIONS:
        text = pattern.sub(replacement, text)
    return text


def read(proc, *parts):
    with open(os.path.join(proc, *parts), "rb") as f:
        return f.read().decode("utf-8", "replace")


def iso(epoch):
    seconds, millis = divmod(int(round(epoch * 1000)), 1000)
    return datetime.fromtimestamp(seconds, timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.") + "%03dZ" % millis


def parse_stat(text):
    """Fields of /proc/<pid>/stat after the command name, which may contain spaces and parentheses."""
    f = text[text.rindex(")") + 2:].split()
    return {"state": f[0], "ppid": int(f[1]), "ticks": int(f[11]) + int(f[12]), "threads": int(f[17]), "start": int(f[19])}


def sample(proc, clock):
    """pid -> parsed stat for every user process, plus host CPU counters and the time of the read."""
    cpu = [int(x) for x in read(proc, "stat").splitlines()[0].split()[1:]]
    procs = {}
    for name in os.listdir(proc):
        if not name.isdigit():
            continue
        try:
            stat = parse_stat(read(proc, name, "stat"))
        except (OSError, ValueError, IndexError):
            continue  # exited while being read
        if int(name) == 2 or stat["ppid"] == 2:
            continue  # kernel thread
        procs[int(name)] = stat
    # busy = everything but idle and iowait
    return {"time": clock(), "busy": sum(cpu) - cpu[3] - cpu[4], "total": sum(cpu), "procs": procs}


def describe(proc, pid):
    """The parts of a process that are read once: user, memory, command and arguments."""
    status = {}
    for line in read(proc, str(pid), "status").splitlines():
        key, _, value = line.partition(":")
        status[key] = value.split()
    uid = int(status["Uid"][0])
    try:
        user = pwd.getpwuid(uid).pw_name
    except KeyError:
        user = str(uid)
    rss_kb = int(status["VmRSS"][0]) if "VmRSS" in status else 0
    comm = read(proc, str(pid), "comm").strip()
    args = read(proc, str(pid), "cmdline").replace("\0", " ").strip()
    args = redact(args[:ARGS_LIMIT * 2])[:ARGS_LIMIT] if args else "[%s]" % comm
    return user, rss_kb * 1024, comm, args


def disks(proc):
    """Real filesystems, one entry per device. The service's own mount namespace shows the root filesystem
    again under /tmp and /var/tmp (PrivateTmp), so the shortest mount path of each device is kept."""
    mounts = []
    for line in read(proc, "mounts").splitlines():
        fields = line.split()
        if len(fields) >= 3 and fields[2] in REAL_FILESYSTEMS:
            mounts.append(re.sub(r"\\([0-7]{3})", lambda m: chr(int(m.group(1), 8)), fields[1]))
    first_of_device = {}
    for mount in sorted(set(mounts), key=lambda m: (len(m), m)):
        try:
            first_of_device.setdefault(os.stat(mount).st_dev, mount)
        except OSError:
            continue
    result = []
    for mount in first_of_device.values():
        st = os.statvfs(mount)
        result.append({"mount": mount, "totalBytes": st.f_blocks * st.f_frsize, "usedBytes": (st.f_blocks - st.f_bfree) * st.f_frsize})
    return result


def meminfo(proc):
    values = {}
    for line in read(proc, "meminfo").splitlines():
        key, _, rest = line.partition(":")
        values[key] = int(rest.split()[0]) * 1024
    return values


@dataclass
class Options:
    """Where and how to sample. The defaults are for a real box; a test passes a fake /proc, a stub sleep and clock."""
    proc: str = "/proc"
    interval: float = 1.0
    sleep: object = time.sleep
    clock: object = time.monotonic
    now: object = time.time
    clk_tck: int = field(default_factory=lambda: os.sysconf("SC_CLK_TCK"))


def host_figures(o, first, second):
    stat_lines = read(o.proc, "stat").splitlines()
    cpu_count = sum(1 for line in stat_lines if re.match(r"cpu\d+ ", line))
    total_delta = second["total"] - first["total"]
    host_cpu = 100.0 * (second["busy"] - first["busy"]) / total_delta if total_delta > 0 else 0.0
    mem = meminfo(o.proc)
    return {
        "hostname": socket.gethostname(),
        "uptimeSeconds": int(float(read(o.proc, "uptime").split()[0])),
        "cpuCount": cpu_count,
        "cpuPercent": round(max(host_cpu, 0.0), 1),
        "load": [float(x) for x in read(o.proc, "loadavg").split()[:3]],
        "memory": {"totalBytes": mem["MemTotal"], "availableBytes": mem["MemAvailable"]},
        "swap": {"totalBytes": mem["SwapTotal"], "freeBytes": mem["SwapFree"]},
        "disks": disks(o.proc),
    }


def boot_time(proc):
    return next(int(line.split()[1]) for line in read(proc, "stat").splitlines() if line.startswith("btime "))


def process_row(o, pid, span, before, after):
    """One process, or None when it exited during the read. span is (seconds between the reads, boot time)."""
    elapsed, boot = span
    try:
        user, rss, comm, args = describe(o.proc, pid)
    except (OSError, ValueError, KeyError, IndexError):
        return None
    cpu = (after["ticks"] - before["ticks"]) / o.clk_tck / elapsed * 100.0
    return {
        "pid": pid, "ppid": after["ppid"], "user": user, "state": after["state"],
        "cpuPercent": round(max(cpu, 0.0), 1), "rssBytes": rss, "threads": after["threads"],
        "startedAt": iso(boot + after["start"] / o.clk_tck), "command": comm, "args": args,
    }


def process_rows(o, first, second, span):
    rows = []
    for pid, after in second["procs"].items():
        before = first["procs"].get(pid)
        if before is None or before["start"] != after["start"]:
            continue  # started after the first read, or the pid was reused
        row = process_row(o, pid, span, before, after)
        if row:
            rows.append(row)
    return sorted(rows, key=lambda p: p["pid"])


def take_snapshot(o):
    first = sample(o.proc, o.clock)
    o.sleep(o.interval)
    second = sample(o.proc, o.clock)
    elapsed = (second["time"] - first["time"]) or o.interval or 1.0
    return {
        "version": VERSION,
        "capturedAt": iso(o.now()),
        "sampleSeconds": round(elapsed, 2),
        "host": host_figures(o, first, second),
        "processes": process_rows(o, first, second, (elapsed, boot_time(o.proc))),
    }


def peer_allowed(address):
    try:
        return any(ipaddress.ip_address(address) in network for network in ALLOWED_NETWORKS)
    except ValueError:
        return False


def make_server(host, port, options):
    lock = threading.Lock()
    cache = {"at": None, "body": b""}

    def snapshot_body():
        # One sample at a time; a request that waited for the lock finds the fresh result and reuses it.
        with lock:
            if cache["at"] is None or time.monotonic() - cache["at"] >= 1.0:
                cache["body"] = json.dumps(take_snapshot(options), separators=(",", ":")).encode()
                cache["at"] = time.monotonic()
            return cache["body"]

    class Handler(BaseHTTPRequestHandler):
        def reply(self, code, body, content_type="application/json"):
            headers = {"Content-Type": content_type}
            if code == 200 and "gzip" in self.headers.get("Accept-Encoding", ""):
                body, headers["Content-Encoding"] = gzip.compress(body), "gzip"
            self.send_response(code)
            for name, value in headers.items():
                self.send_header(name, value)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            if not peer_allowed(self.client_address[0]):
                self.reply(403, b"forbidden", "text/plain")
            elif self.path == "/healthz":
                self.reply(200, b"ok", "text/plain")
            elif self.path == "/v1/snapshot":
                self.reply(200, snapshot_body())
            else:
                self.reply(404, b"not found", "text/plain")

        def log_message(self, *args):
            pass

    server = ThreadingHTTPServer((host, port), Handler)
    server.daemon_threads = True
    return server


if __name__ == "__main__":
    make_server("0.0.0.0", int(os.environ.get("CRABBOX_AGENT_PORT", "9910")), Options(
        proc=os.environ.get("CRABBOX_AGENT_PROC", "/proc"), interval=float(os.environ.get("CRABBOX_AGENT_INTERVAL", "1.0")),
    )).serve_forever()

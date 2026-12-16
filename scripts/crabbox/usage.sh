#!/usr/bin/env bash
# Runs on the laptop. Box-hours per person and instance type in the oxy-playground account, with an
# estimated cost. Read-only: CloudTrail lookups, describe-instances and the AWS price list.
#
#   AWS_PROFILE=oxy-playground scripts/crabbox/usage.sh                     # today, laptop's time zone
#   AWS_PROFILE=oxy-playground scripts/crabbox/usage.sh --since month       # this calendar month
#   AWS_PROFILE=oxy-playground scripts/crabbox/usage.sh --since 2026-12-01 --until 2026-12-03 --boxes
#   just crabbox-usage --since month
#
#   --since today|month|<YYYY-MM-DD>|<ISO time>   start of the window (default today); a bare date is
#                                                  midnight in the laptop's time zone
#   --until now|<YYYY-MM-DD>|<ISO time>           end of the window (default now)
#   --boxes                                        also list every box: owner, slug, start, end, how known
#   --regions "<r> ..."                            default "ap-southeast-1 us-west-2" (the boxes moved
#                                                  from Oregon to Singapore on 2026-12-03)
#
# WHERE EACH NUMBER COMES FROM. A box removes itself by shutting down (idle, ttl or max life), and that
# leaves no TerminateInstances event, so its end has to be found another way. Per box:
#   start  its RunInstances event (CloudTrail keeps 90 days). The event also names who leased it, even
#          for a box from before up.sh tagged crabbox:owner, so the owner is read from there. Except a
#          box leased from a Claude Code cloud session: those share the crabbox-cloud-agent key, so the
#          owner is the box's crabbox:owner tag, cloud/<email> (self-reported; see cloud_owner).
#   end    exact:    still running (counted to now); terminated recently enough that describe-instances
#                    still shows it, with the time in its StateTransitionReason (about an hour); or a
#                    TerminateInstances/StopInstances event (down.sh, crabbox stop).
#          estimate: the box removed itself. Its end is the expires_at Crabbox wrote in the box's newest
#                    CreateTags event: every crabbox command and heartbeat moves it, and the box powers
#                    off when it passes (seen 2026-12-04: a box whose last expires_at was 07:57:21 sent
#                    its last tag update at 07:57:29 and nothing after). Never before the box's last
#                    CloudTrail event, never after created_at + max_ttl_secs. The `low` column counts
#                    such a box only to its last event, the least it can have run.
# Each box is clipped to the window, so a box that started yesterday counts only its hours today. The
# RunInstances lookup starts 24 hours before the window (Crabbox's longest lease) to find those.
# Cost is the on-demand instance price from the AWS price list for the box's type and region. It leaves
# out the 200 GB root volume (about $0.03 an hour) and data transfer.
#
# `crabbox usage` exists but needs the optional coordinator, which only knows the boxes of people signed
# in to it, so it cannot answer this for everyone.
#
#   CRABBOX_USAGE_NOW=<epoch>  pretend it is this time (scripts/crabbox/usage.test.sh)
set -euo pipefail
[ -n "${AWS_PROFILE:-}" ] || { echo "AWS_PROFILE is not set. Run: export AWS_PROFILE=oxy-playground" >&2; exit 1; }
exec python3 -I -c "$(sed -n '/^# --- python ---$/,$p' "${BASH_SOURCE[0]}")" "$@"

# --- python ---
import argparse
import datetime as dt
import json
import os
import re
import subprocess
import sys

UTC = dt.timezone.utc
LOOKBACK = 24 * 3600  # Crabbox's longest lease: a box that started this long before the window can run into it
LOCATIONS = {"ap-southeast-1": "Asia Pacific (Singapore)", "us-west-2": "US West (Oregon)",
             "us-east-1": "US East (N. Virginia)", "eu-west-1": "EU (Ireland)"}


def die(msg):
    print(f"usage.sh: {msg}", file=sys.stderr)
    sys.exit(1)


def aws(*args, tolerant=False):
    """The JSON an aws call prints. A failed call exits with the CLI's own message (an expired SSO session,
    AccessDenied), or returns None when tolerant."""
    r = subprocess.run(["aws", *args, "--output", "json"], capture_output=True, text=True)
    if r.returncode:
        if tolerant:
            return None
        die(f"aws {' '.join(args[:2])} failed: {r.stderr.strip() or 'exit ' + str(r.returncode)}")
    return json.loads(r.stdout) if r.stdout.strip() else {}


def parse_time(s, now):
    local = dt.datetime.now().astimezone().tzinfo
    if s == "now":
        return now
    if s == "today":
        d = now.astimezone(local)
        return d.replace(hour=0, minute=0, second=0, microsecond=0)
    if s == "month":
        d = now.astimezone(local)
        return d.replace(day=1, hour=0, minute=0, second=0, microsecond=0)
    try:
        t = dt.datetime.fromisoformat(s.replace("Z", "+00:00"))
    except ValueError:
        die(f"cannot read the time {s!r}: use today, month, now, YYYY-MM-DD or an ISO time")
    return t if t.tzinfo else t.replace(tzinfo=local)


def ts(s):
    return dt.datetime.fromisoformat(s.replace("Z", "+00:00")).timestamp()


def lookup(region, key, value, start=None, end=None, max_items=None):
    args = ["cloudtrail", "lookup-events", "--region", region,
            "--lookup-attributes", f"AttributeKey={key},AttributeValue={value}"]
    if start is not None:
        args += ["--start-time", dt.datetime.fromtimestamp(start, UTC).strftime("%Y-%m-%dT%H:%M:%SZ")]
    if end is not None:
        args += ["--end-time", dt.datetime.fromtimestamp(end, UTC).strftime("%Y-%m-%dT%H:%M:%SZ")]
    if max_items:
        args += ["--max-items", str(max_items)]
    # Newest first, as lookup-events returns them.
    return [json.loads(e["CloudTrailEvent"]) for e in aws(*args).get("Events", [])]


def owner_of(identity):
    # As lib.sh's owner_from_arn: the session name of an assumed role, the name of an IAM user.
    arn = identity.get("arn", "")
    if re.match(r"arn:aws:sts::\d+:assumed-role/.+/.+", arn) or re.match(r"arn:aws:iam::\d+:user/.+", arn):
        return arn.rsplit("/", 1)[1]
    return arn or identity.get("principalId", "?")


def tags_of(event):
    p = event.get("requestParameters") or {}
    if "tagSet" in p:  # CreateTags
        return {t["key"]: t.get("value", "") for t in p["tagSet"].get("items", [])}
    for spec in (p.get("tagSpecificationSet") or {}).get("items", []):  # RunInstances
        if spec.get("resourceType") == "instance":
            return {t["key"]: t.get("value", "") for t in spec.get("tags", [])}
    return {}


def launches(region, start, end):
    """The Crabbox boxes launched in [start, end): {instance id: box}."""
    boxes = {}
    for e in lookup(region, "EventName", "RunInstances", start, end):
        tags = tags_of(e)
        if e.get("errorCode") or tags.get("crabbox") != "true":
            continue  # a capacity error lease_box retried past, or not a Crabbox box
        for item in ((e.get("responseElements") or {}).get("instancesSet") or {}).get("items", []):
            boxes[item["instanceId"]] = {
                "id": item["instanceId"], "region": region, "owner": owner_of(e.get("userIdentity", {})),
                "type": item.get("instanceType") or e["requestParameters"].get("instanceType", "?"),
                "slug": tags.get("slug", "?"), "start": ts(e["eventTime"]),
                "created": int(tags.get("created_at") or ts(e["eventTime"])),
                "max_ttl": int(tags.get("max_ttl_secs") or LOOKBACK),
                "expires": int(tags["expires_at"]) if tags.get("expires_at", "").isdigit() else None,
            }
    return boxes


TRANSITION = re.compile(r"\((\d{4}-\d\d-\d\d \d\d:\d\d:\d\d) GMT\)")


def visible(region):
    """What describe-instances still shows of the Crabbox boxes: {instance id: (state, end or None)},
    and {instance id: its crabbox:owner tag}."""
    out, owners = {}, {}
    data = aws("ec2", "describe-instances", "--region", region, "--filters", "Name=tag:crabbox,Values=true")
    for r in data.get("Reservations", []):
        for i in r.get("Instances", []):
            state = i["State"]["Name"]
            m = TRANSITION.search(i.get("StateTransitionReason") or "")
            end = dt.datetime.strptime(m.group(1), "%Y-%m-%d %H:%M:%S").replace(tzinfo=UTC).timestamp() if m else None
            out[i["InstanceId"]] = (state, end)
            for t in i.get("Tags") or []:
                if t.get("Key") == "crabbox:owner" and t.get("Value"):
                    owners[i["InstanceId"]] = t["Value"]
    return out, owners


CLOUD_AGENT = "crabbox-cloud-agent"


def cloud_owner(box, owners):
    """Who a box leased from a Claude Code cloud session belongs to. Every such session leases with the
    shared crabbox-cloud-agent key (cloud-session.sh), so the RunInstances event names no person; up.sh
    tags the box crabbox:owner=cloud/<email> right after the lease, from CRABBOX_OWNER in the person's own
    cloud environment (lib.sh, tag_box_owner). AWS did not check that name, which the cloud/ prefix says.
    From describe-instances while AWS shows the box, else from that CreateTags event, in its first hour.
    A box with neither stays under crabbox-cloud-agent."""
    if box["id"] in owners:
        return owners[box["id"]]
    for e in lookup(box["region"], "ResourceName", box["id"], box["start"], box["start"] + 3600):
        if e.get("eventName") == "CreateTags" and not e.get("errorCode"):
            o = tags_of(e).get("crabbox:owner", "")
            if o:
                return o
    return box["owner"]


def stops(region, start, end):
    """{instance id: time} from TerminateInstances and StopInstances events in the window."""
    out = {}
    for name in ("TerminateInstances", "StopInstances"):
        for e in lookup(region, "EventName", name, start, end):
            if e.get("errorCode"):
                continue
            for item in ((e.get("requestParameters") or {}).get("instancesSet") or {}).get("items", []):
                t = ts(e["eventTime"])
                out[item["instanceId"]] = min(t, out.get(item["instanceId"], t))
    return out


def resolve_end(box, vis, stopped, now):
    """Sets box end, low (the least it ran to) and how ('running', 'exact' or 'estimate')."""
    state, vis_end = vis.get(box["id"], (None, None))
    if state in ("pending", "running"):
        box.update(end=now, low=now, how="running")
        return
    if state is not None and vis_end is not None:
        box.update(end=vis_end, low=vis_end, how="exact")
        return
    if box["id"] in stopped:
        box.update(end=stopped[box["id"]], low=stopped[box["id"]], how="exact")
        return
    if state == "shutting-down":
        box.update(end=now, low=now, how="exact")
        return
    # Removed itself. The newest events on the instance: a stop we missed, or Crabbox's last expires_at.
    events = lookup(box["region"], "ResourceName", box["id"], max_items=20)
    last = max([ts(e["eventTime"]) for e in events] + [box["start"]])
    expires = None
    for e in events:  # newest first
        if e.get("eventName") in ("TerminateInstances", "StopInstances") and not e.get("errorCode"):
            box.update(end=ts(e["eventTime"]), low=ts(e["eventTime"]), how="exact")
            return
        v = tags_of(e).get("expires_at", "") if e.get("eventName") == "CreateTags" else ""
        if v.isdigit():
            expires = int(v)
            break
    if expires is None:
        expires = box["expires"] if box["expires"] is not None else box["created"] + box["max_ttl"]
    end = min(max(expires, last), box["created"] + box["max_ttl"], now)
    box.update(end=end, low=min(last, end), how="estimate")


def hours(a, b, since, until):
    return max(0.0, min(b, until) - max(a, since)) / 3600


def price(type_, region, cache):
    key = (type_, region)
    if key not in cache:
        cache[key] = None
        loc = LOCATIONS.get(region)
        if loc:
            try:
                data = aws("pricing", "get-products", "--region", "us-east-1", "--service-code", "AmazonEC2",
                           "--filters", f"Type=TERM_MATCH,Field=instanceType,Value={type_}",
                           f"Type=TERM_MATCH,Field=location,Value={loc}",
                           "Type=TERM_MATCH,Field=operatingSystem,Value=Linux",
                           "Type=TERM_MATCH,Field=tenancy,Value=Shared",
                           "Type=TERM_MATCH,Field=preInstalledSw,Value=NA",
                           "Type=TERM_MATCH,Field=capacitystatus,Value=Used", tolerant=True) or {}
                for p in data.get("PriceList", [])[:1]:
                    p = json.loads(p) if isinstance(p, str) else p
                    for term in p["terms"]["OnDemand"].values():
                        for dim in term["priceDimensions"].values():
                            cache[key] = float(dim["pricePerUnit"]["USD"])
            except (KeyError, ValueError):
                pass
    return cache[key]


def fmt_time(t, tz):
    return dt.datetime.fromtimestamp(t, UTC).astimezone(tz).strftime("%Y-%m-%d %H:%M")


def main():
    ap = argparse.ArgumentParser(prog="usage.sh", description="Crabbox box-hours per person")
    ap.add_argument("--since", default="today")
    ap.add_argument("--until", default="now")
    ap.add_argument("--boxes", action="store_true")
    ap.add_argument("--regions", default="ap-southeast-1 us-west-2")
    a = ap.parse_args()
    env_now = os.environ.get("CRABBOX_USAGE_NOW")
    now_dt = dt.datetime.fromtimestamp(int(env_now), UTC) if env_now else dt.datetime.now(UTC)
    now = now_dt.timestamp()
    since, until = parse_time(a.since, now_dt).timestamp(), min(parse_time(a.until, now_dt).timestamp(), now)
    if since >= until:
        die("--since must be before --until")
    local = dt.datetime.now().astimezone().tzinfo

    boxes = []
    for region in a.regions.split():
        found = launches(region, since - LOOKBACK, until)
        if not found:
            continue
        (vis, owners), stopped = visible(region), stops(region, since - LOOKBACK, now)
        for box in found.values():
            if box["owner"] == CLOUD_AGENT:
                box["owner"] = cloud_owner(box, owners)
            resolve_end(box, vis, stopped, now)
            box["hours"] = hours(box["start"], box["end"], since, until)
            box["low_hours"] = hours(box["start"], box["low"], since, until)
            if box["hours"] > 0 or box["start"] < until <= box["end"]:
                boxes.append(box)

    offset = dt.datetime.now(local).strftime("%z")
    print(f"Crabbox box-hours from {fmt_time(since, local)} to {fmt_time(until, local)} "
          f"(laptop time, UTC{offset[:3]}:{offset[3:]}), regions {a.regions}")
    if not boxes:
        print("No Crabbox box ran in this window.")
        return
    prices, rows = {}, {}
    for b in boxes:
        r = rows.setdefault((b["owner"], b["type"], b["region"]),
                            {"boxes": 0, "hours": 0.0, "est": 0.0, "low": 0.0, "running": 0})
        r["boxes"] += 1
        r["hours"] += b["hours"]
        r["low"] += b["low_hours"]
        r["est"] += b["hours"] if b["how"] == "estimate" else 0.0
        r["running"] += b["how"] == "running"
    head = f"{'owner':<24} {'type':<14} {'region':<15} {'boxes':>5} {'hours':>7} {'est':>6} {'low':>7} {'$/h':>6} {'cost':>8}"
    print(head)
    print("-" * len(head))
    tot = {"boxes": 0, "hours": 0.0, "est": 0.0, "low": 0.0, "cost": 0.0, "unpriced": False}
    per_owner = {}
    for (owner, type_, region), r in sorted(rows.items()):
        p = price(type_, region, prices)
        cost = r["hours"] * p if p is not None else None
        live = f" ({r['running']} running)" if r["running"] else ""
        print(f"{owner:<24} {type_:<14} {region:<15} {r['boxes']:>5} {r['hours']:>7.2f} {r['est']:>6.2f} "
              f"{r['low']:>7.2f} {(f'{p:.3f}' if p is not None else '?'):>6} "
              f"{(f'${cost:.2f}' if cost is not None else '?'):>8}{live}")
        o = per_owner.setdefault(owner, [0.0, 0.0, False])
        o[0] += r["hours"]
        o[1] += cost or 0.0
        o[2] = o[2] or cost is None
        for k in ("boxes", "hours", "est", "low"):
            tot[k] += r[k]
        tot["cost"] += cost or 0.0
        tot["unpriced"] = tot["unpriced"] or cost is None
    print("-" * len(head))
    for owner, (h, c, unpriced) in sorted(per_owner.items()):
        print(f"{owner:<24} {'all':<14} {'':<15} {'':>5} {h:>7.2f} {'':>6} {'':>7} {'':>6} "
              f"{('$%.2f' % c) + ('+?' if unpriced else ''):>8}")
    print(f"{'TOTAL':<24} {'':<14} {'':<15} {tot['boxes']:>5} {tot['hours']:>7.2f} {tot['est']:>6.2f} "
          f"{tot['low']:>7.2f} {'':>6} {('$%.2f' % tot['cost']) + ('+?' if tot['unpriced'] else ''):>8}")
    print()
    print("hours: box-hours in the window. est: the part of hours whose end is an estimate (the box removed")
    print("itself; its end is the expiry Crabbox last set). low: hours if each such box stopped at its last")
    print("CloudTrail event, the least it can have run. cost: on-demand instance price only.")
    if a.boxes:
        print()
        print(f"{'owner':<24} {'slug':<28} {'type':<14} {'start':<16} {'end':<16} {'hours':>6}  how")
        for b in sorted(boxes, key=lambda b: b["start"]):
            print(f"{b['owner']:<24} {b['slug']:<28} {b['type']:<14} {fmt_time(b['start'], local):<16} "
                  f"{fmt_time(b['end'], local):<16} {b['hours']:>6.2f}  {b['how']}")


main()

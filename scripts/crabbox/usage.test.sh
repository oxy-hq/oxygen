#!/usr/bin/env bash
# Runs on the laptop and touches no AWS account: scripts/crabbox/usage.test.sh
#
# Tests how a box is tagged with its owner (lib.sh: owner_from_arn, tag_box_owner) and how usage.sh counts
# box-hours: where each box's end comes from (running, describe-instances, a TerminateInstances event, or
# Crabbox's last expires_at), clipping to the window, the max-life cap, and which launches are not boxes.
# `aws` is a stub on PATH that answers from fixture files; the clock is CRABBOX_USAGE_NOW.
# shellcheck disable=SC2016  # the expected rows hold literal dollar amounts
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/usage-test.XXXXXX")
trap 'rm -rf "$work"' EXIT
fails=0
check() { # <name> <expected> <actual>
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: expected [$2], got [$3]"; fails=$((fails + 1)); fi
}

# --- the aws stub ----------------------------------------------------------------------------------
mkdir -p "$work/bin" "$work/fx"
cat >"$work/bin/aws" <<'STUB'
#!/usr/bin/env bash
# Answers from $STUB_FX/<region>/...; logs create-tags calls to $STUB_FX/create-tags.log.
set -euo pipefail
svc=$1 op=$2; shift 2
region="" attr="" query="" itype=""
all="$*"
while [ "$#" -gt 0 ]; do
  case $1 in
    --region) region=$2; shift 2 ;;
    --lookup-attributes) attr=$2; shift 2 ;;
    --query) query=$2; shift 2 ;;
    --filters)
      shift
      while [ "$#" -gt 0 ] && [ "${1#--}" = "$1" ]; do
        case $1 in Type=TERM_MATCH,Field=instanceType,Value=*) itype=${1##*=} ;; esac
        shift
      done ;;
    *) shift ;;
  esac
done
json() { if [ -f "$1" ]; then cat "$1"; else echo "$2"; fi; }
if [ -n "${STUB_FAIL:-}" ] && [ "$svc" = cloudtrail ]; then echo "$STUB_FAIL" >&2; exit 255; fi
case $svc.$op in
  sts.get-caller-identity) echo "$STUB_ARN" ;;
  ec2.describe-instances)
    if [ -n "$query" ]; then json "$STUB_FX/$region/ids.txt" ""; else json "$STUB_FX/$region/describe.json" '{"Reservations":[]}'; fi ;;
  ec2.create-tags) echo "$all" >>"$STUB_FX/create-tags.log" ;;
  cloudtrail.lookup-events)
    v=${attr##*AttributeValue=}
    case $attr in
      AttributeKey=EventName,*) json "$STUB_FX/$region/event-$v.json" '{"Events":[]}' ;;
      AttributeKey=ResourceName,*) json "$STUB_FX/$region/resource-$v.json" '{"Events":[]}' ;;
    esac ;;
  pricing.get-products)
    # One known price: c9gd.4xlarge at $1.00 an hour, anywhere.
    if [ "$itype" = c9gd.4xlarge ]; then
      echo '{"PriceList":["{\"terms\":{\"OnDemand\":{\"x\":{\"priceDimensions\":{\"y\":{\"pricePerUnit\":{\"USD\":\"1.0000\"}}}}}}}"]}'
    else
      echo '{"PriceList":[]}'
    fi ;;
  *) echo "stub aws: unexpected $svc $op" >&2; exit 2 ;;
esac
STUB
chmod +x "$work/bin/aws"
export PATH="$work/bin:$PATH" STUB_FX="$work/fx" AWS_PROFILE=stub TZ=UTC

# --- tagging (lib.sh) ------------------------------------------------------------------------------
# shellcheck source=scripts/crabbox/lib.sh
. "$here/lib.sh"
check "owner of an SSO session is its session name" "tay@oxy.tech" \
  "$(owner_from_arn arn:aws:sts::618867225814:assumed-role/AWSReservedSSO_AdministratorAccess_452c4122f437f894/tay@oxy.tech)"
check "owner of an IAM user is its user name" "ci-bot" "$(owner_from_arn arn:aws:iam::618867225814:user/ci-bot)"
check "any other ARN is kept whole" "arn:aws:iam::618867225814:root" "$(owner_from_arn arn:aws:iam::618867225814:root)"

mkdir -p "$work/fx/$CRABBOX_REGION"
printf 'i-0abc\n' >"$work/fx/$CRABBOX_REGION/ids.txt"
out=$(STUB_ARN=arn:aws:sts::1:assumed-role/AWSReservedSSO_Admin/alice@oxy.tech tag_box_owner alice-feat)
check "tag_box_owner reports the tags" "tagged i-0abc crabbox:owner=alice@oxy.tech crabbox:slug=alice-feat" "$out"
check "tag_box_owner tags only the box it found, from the laptop" \
  "--region $CRABBOX_REGION --resources i-0abc --tags Key=crabbox:owner,Value=alice@oxy.tech Key=crabbox:slug,Value=alice-feat" \
  "$(cat "$work/fx/create-tags.log")"
rm -f "$work/fx/$CRABBOX_REGION/ids.txt" "$work/fx/create-tags.log"
rc=0
STUB_ARN=arn:aws:sts::1:assumed-role/R/alice@oxy.tech tag_box_owner gone-slug 2>/dev/null || rc=$?
check "tag_box_owner fails when no box carries the slug" 1 "$rc"
check "... and tags nothing" no "$([ -f "$work/fx/create-tags.log" ] && echo yes || echo no)"
check "up.sh tags only a box it leased (one call, inside the new-lease branch)" 1 \
  "$(awk '/^else$/ {inlease=1} /^fi$/ {inlease=0} inlease && /tag_box_owner "\$slug"/' "$here/up.sh" | grep -c .)"

# --- usage.sh fixtures -----------------------------------------------------------------------------
# The day is 2026-12-04 UTC and it is 12:00. Times are hours of that day unless noted.
python3 -I - "$work/fx" <<'PY'
import json, os, sys, datetime as dt
fx = sys.argv[1]
day = dt.datetime(2026, 12, 4, tzinfo=dt.timezone.utc)
def at(h): return day + dt.timedelta(hours=h)
def iso(h): return at(h).strftime("%Y-%m-%dT%H:%M:%SZ")
def epoch(h): return str(int(at(h).timestamp()))
def user(name): return {"type": "AssumedRole", "arn": f"arn:aws:sts::1:assumed-role/AWSReservedSSO_Admin/{name}"}
def wrap(events): return {"Events": [{"CloudTrailEvent": json.dumps(e)} for e in events]}
def agent(): return {"type": "IAMUser", "arn": "arn:aws:iam::1:user/crabbox-cloud-agent"}
def run(iid, h, who, type_, slug, max_ttl=14400, crabbox=True, error=None, ident=None):
    tags = [{"key": "slug", "value": slug}, {"key": "created_at", "value": epoch(h)},
            {"key": "max_ttl_secs", "value": str(max_ttl)}, {"key": "expires_at", "value": epoch(h + 1)}]
    if crabbox:
        tags.append({"key": "crabbox", "value": "true"})
    e = {"eventName": "RunInstances", "eventTime": iso(h), "userIdentity": ident or user(who),
         "requestParameters": {"instanceType": type_,
                               "tagSpecificationSet": {"items": [{"resourceType": "instance", "tags": tags}]}}}
    if error:
        e["errorCode"] = error
    else:
        e["responseElements"] = {"instancesSet": {"items": [{"instanceId": iid, "instanceType": type_}]}}
    return e
def term(iid, h, who="alice@oxy.tech"):
    return {"eventName": "TerminateInstances", "eventTime": iso(h), "userIdentity": user(who),
            "requestParameters": {"instancesSet": {"items": [{"instanceId": iid}]}}}
def touch(iid, h, expires_h):
    return {"eventName": "CreateTags", "eventTime": iso(h),
            "requestParameters": {"resourcesSet": {"items": [{"resourceId": iid}]},
                                  "tagSet": {"items": [{"key": "expires_at", "value": epoch(expires_h)}]}}}
def owner_tag(iid, h, owner="bob@oxy.tech"):  # up.sh's own tag: no expires_at, so it says nothing about the end
    return {"eventName": "CreateTags", "eventTime": iso(h),
            "requestParameters": {"resourcesSet": {"items": [{"resourceId": iid}]},
                                  "tagSet": {"items": [{"key": "crabbox:owner", "value": owner}]}}}
def write(region, name, data):
    os.makedirs(f"{fx}/{region}", exist_ok=True)
    with open(f"{fx}/{region}/{name}", "w") as f:
        json.dump(data, f)

sg, us = "ap-southeast-1", "us-west-2"
write(sg, "event-RunInstances.json", wrap([  # newest first, as CloudTrail returns them
    run("i-a", 10, "alice@oxy.tech", "c9gd.4xlarge", "alice-running"),       # still running: 2 h
    run("i-h", 6, "bob@oxy.tech", "c9gd.4xlarge", "bob-short", max_ttl=3600),  # expiry past its 1 h max life
    run("i-c", 5, "alice@oxy.tech", "c9gd.4xlarge", "alice-downed"),         # TerminateInstances at 6: 1 h
    run("i-b", 8, "alice@oxy.tech", "c9gd.4xlarge", "alice-recent"),         # describe shows its end, 9:30
    run("i-f", 3, "alice@oxy.tech", "c9gd.4xlarge", "alice-nocap", error="InsufficientInstanceCapacity"),
    run("i-g", 3, "alice@oxy.tech", "t3.micro", "not-a-box", crabbox=False),
    run("i-d", 1, "bob@oxy.tech", "c9gd.4xlarge", "bob-idle"),               # removed itself at 3:30
    run("i-e", -2, "alice@oxy.tech", "c9gd.4xlarge", "alice-overnight"),     # 22:00 yesterday, down at 2
    run("i-old", -30, "alice@oxy.tech", "c9gd.4xlarge", "alice-ancient"),    # ended before the window
    run("i-k", 11, "", "c9gd.4xlarge", "carol-cloud", ident=agent()),        # cloud session, running: 1 h
    run("i-m", 7, "", "c9gd.4xlarge", "carol-cloud-2", ident=agent()),       # cloud session, downed at 8
    run("i-n", 9, "", "c9gd.4xlarge", "nobody-cloud", ident=agent()),        # cloud session, never tagged
]))
write(sg, "event-TerminateInstances.json", wrap([term("i-c", 6), term("i-e", 2), term("i-old", -27),
                                                 term("i-m", 8), term("i-n", 9.5)]))
write(sg, "describe.json", {"Reservations": [{"Instances": [
    {"InstanceId": "i-a", "State": {"Name": "running"}, "StateTransitionReason": ""},
    {"InstanceId": "i-k", "State": {"Name": "running"}, "StateTransitionReason": "",
     "Tags": [{"Key": "crabbox:owner", "Value": "cloud/carol@oxy.tech"}]},
    {"InstanceId": "i-b", "State": {"Name": "terminated"},
     "StateTransitionReason": "User initiated (2026-12-04 09:30:00 GMT)"},
]}]})
write(sg, "resource-i-d.json", wrap([touch("i-d", 2.5, 3.5), touch("i-d", 2, 3), owner_tag("i-d", 1)]))
write(sg, "resource-i-h.json", wrap([owner_tag("i-h", 6.6), touch("i-h", 6.5, 9)]))
write(sg, "resource-i-m.json", wrap([touch("i-m", 7.5, 8.5), owner_tag("i-m", 7.05, "cloud/carol@oxy.tech")]))
write(us, "event-RunInstances.json", wrap([run("i-u", 4, "bob@oxy.tech", "m9gd.2xlarge", "bob-oregon")]))
write(us, "event-TerminateInstances.json", wrap([term("i-u", 5, "bob@oxy.tech")]))
PY

now=$(python3 -c 'import datetime as d; print(int(d.datetime(2026,12,4,12,tzinfo=d.timezone.utc).timestamp()))')
out=$(CRABBOX_USAGE_NOW=$now "$here/usage.sh" --since 2026-12-04 --boxes)
# row <owner> <type> <region>: that row's boxes, hours, est, low, $/h and cost
row() { awk -v o="$1" -v t="$2" -v r="$3" '$1 == o && $2 == t && $3 == r { print $4, $5, $6, $7, $8, $9; exit }' <<<"$out"; }
box() { awk -v s="$1" '$2 == s { print $(NF-1), $NF; exit }' <<<"$out"; }

check "the window is the day, in the laptop's time zone" \
  "Crabbox box-hours from 2026-12-04 00:00 to 2026-12-04 12:00 (laptop time, UTC+00:00), regions ap-southeast-1 us-west-2" \
  "$(head -1 <<<"$out")"
check "alice: running, describe-instances, two TerminateInstances, one clipped to the window" \
  '4 6.50 0.00 6.50 1.000 $6.50' "$(row alice@oxy.tech c9gd.4xlarge ap-southeast-1)"
check "a running box counts to now and says so" "(1" "$(awk '$1 == "alice@oxy.tech" && $3 == "ap-southeast-1" { print $(NF-1) }' <<<"$out")"
check "a box from yesterday counts only its hours in the window" "2.00 exact" "$(box alice-overnight)"
check "a box that ended before the window is not listed" "" "$(box alice-ancient)"
check "a failed launch and a launch without the crabbox tag are not boxes" "" "$(box alice-nocap)$(box not-a-box)"
check "a box that removed itself ends at the last expires_at Crabbox wrote, not at up.sh's owner tag" \
  "2.50 estimate" "$(box bob-idle)"
check "... capped at created_at + max_ttl_secs" "1.00 estimate" "$(box bob-short)"
check "bob: estimates, with low counting each to its last event" \
  '2 3.50 3.50 2.10 1.000 $3.50' "$(row bob@oxy.tech c9gd.4xlarge ap-southeast-1)"
check "the old region is read too, and an unknown price shows ?" \
  '1 1.00 0.00 1.00 ? ?' "$(row bob@oxy.tech m9gd.2xlarge us-west-2)"
check "per-owner total marks an unpriced part" '4.50 $3.50+?' \
  "$(awk '$1 == "bob@oxy.tech" && $2 == "all" { print $3, $4 }' <<<"$out")"
check "a cloud-session box counts under its owner tag: from describe-instances, else its CreateTags event" \
  '2 2.00 0.00 2.00 1.000 $2.00' "$(row cloud/carol@oxy.tech c9gd.4xlarge ap-southeast-1)"
check "... and one never tagged stays under the shared key" \
  '1 0.50 0.00 0.50 1.000 $0.50' "$(row crabbox-cloud-agent c9gd.4xlarge ap-southeast-1)"
check "the total" '10 13.50 3.50 12.10 $12.50+?' "$(awk '$1 == "TOTAL" { print $2, $3, $4, $5, $6 }' <<<"$out")"

empty=$(CRABBOX_USAGE_NOW=$now "$here/usage.sh" --since 2026-11-01 --until 2026-11-02)
check "a window with no box says so" "No Crabbox box ran in this window." "$(tail -1 <<<"$empty")"
rc=0
CRABBOX_USAGE_NOW=$now "$here/usage.sh" --since tomorrow >/dev/null 2>&1 || rc=$?
check "an unreadable time is refused" 1 "$rc"
rc=0
err=$(STUB_FAIL="Error when retrieving token from sso: Token has expired and refresh failed" \
  CRABBOX_USAGE_NOW=$now "$here/usage.sh" 2>&1 >/dev/null) || rc=$?
check "a failed aws call exits 1" 1 "$rc"
check "... with the CLI's own message, not a traceback" \
  "usage.sh: aws cloudtrail lookup-events failed: Error when retrieving token from sso: Token has expired and refresh failed" "$err"

if [ "$fails" -gt 0 ]; then
  echo "$fails failed"
  echo "--- usage.sh output ---"
  echo "$out"
  exit 1
fi
echo "all passed"

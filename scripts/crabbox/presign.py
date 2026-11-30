#!/usr/bin/env python3
"""Runs on the laptop. Prints a presigned S3 URL for one object.

    presign.py GET|PUT <bucket> <key> [--expires 900] [--region us-west-2]

This is how a box reads and writes the build cache without holding a credential: the laptop, which
already has AWS credentials for Crabbox, signs a URL for exactly one object and one method, valid for a
few minutes, and passes it to a script on the box.

`aws s3 presign` only signs GET, and boto3 is not on every laptop, so this signs SigV4 itself with the
standard library. Credentials come from `aws configure export-credentials` (AWS_PROFILE is honoured).
"""

import argparse
import datetime
import hashlib
import hmac
import json
import subprocess
import sys
import urllib.parse


def credentials():
    out = subprocess.run(
        ["aws", "configure", "export-credentials", "--format", "process"],
        capture_output=True,
        text=True,
    )
    if out.returncode != 0:
        sys.exit(f"aws configure export-credentials failed: {out.stderr.strip()}")
    return json.loads(out.stdout)


def sign(key, msg):
    return hmac.new(key, msg.encode(), hashlib.sha256).digest()


def presign(request, creds):
    """`request` carries method, bucket, key, region and expires: the parsed command line."""
    method, bucket, key, region, expires = request.method, request.bucket, request.key, request.region, request.expires
    host = f"{bucket}.s3.{region}.amazonaws.com"
    now = datetime.datetime.now(datetime.timezone.utc)
    amz_date = now.strftime("%Y%m%dT%H%M%SZ")
    date = now.strftime("%Y%m%d")
    scope = f"{date}/{region}/s3/aws4_request"
    query = {
        "X-Amz-Algorithm": "AWS4-HMAC-SHA256",
        "X-Amz-Credential": f"{creds['AccessKeyId']}/{scope}",
        "X-Amz-Date": amz_date,
        "X-Amz-Expires": str(expires),
        "X-Amz-SignedHeaders": "host",
    }
    if creds.get("SessionToken"):
        query["X-Amz-Security-Token"] = creds["SessionToken"]
    canonical_query = "&".join(
        f"{urllib.parse.quote(k, safe='')}={urllib.parse.quote(v, safe='')}" for k, v in sorted(query.items())
    )
    path = "/" + urllib.parse.quote(key, safe="/")
    canonical = "\n".join([method, path, canonical_query, f"host:{host}\n", "host", "UNSIGNED-PAYLOAD"])
    to_sign = "\n".join(["AWS4-HMAC-SHA256", amz_date, scope, hashlib.sha256(canonical.encode()).hexdigest()])
    k = sign(("AWS4" + creds["SecretAccessKey"]).encode(), date)
    for part in (region, "s3", "aws4_request"):
        k = sign(k, part)
    signature = hmac.new(k, to_sign.encode(), hashlib.sha256).hexdigest()
    return f"https://{host}{path}?{canonical_query}&X-Amz-Signature={signature}"


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("method", choices=["GET", "PUT"])
    ap.add_argument("bucket")
    ap.add_argument("key")
    ap.add_argument("--expires", type=int, default=900, help="seconds the URL stays valid (default 900)")
    ap.add_argument("--region", default="us-west-2")
    print(presign(ap.parse_args(), credentials()))


if __name__ == "__main__":
    main()

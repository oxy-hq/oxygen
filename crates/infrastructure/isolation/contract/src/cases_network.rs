//! The network cases that need a profile with a real egress boundary: what
//! `Network::PublicOnly` means once a backend grants it.

use oxy_isolation::Refused;

use super::*;

/// Addresses no `PublicOnly` environment may connect to: the cloud metadata
/// service (the one a NAT rule in the guest once hid from a filter), the
/// private ranges, and carrier-grade NAT space. The harness adds the ones only
/// the backend knows (the cluster's DNS and API server).
const ALWAYS_BLOCKED: [&str; 5] = [
    "169.254.169.254:80",
    "10.0.0.2:53",
    "172.16.0.1:80",
    "192.168.0.1:80",
    "100.64.0.1:80",
];

/// A public address that accepts a TCP connection, the positive control: the
/// way the script connects is only evidence of "blocked" if it can connect here.
const PUBLIC_CONTROL: &str = "1.1.1.1 443";

/// What the guest runs: connect with `nc`, which exits 0 only on a connection.
/// The targets are tried at once (a dropped packet costs the full timeout).
/// Prints one `reachable ...` line per blocked address it reached; exit 3 if
/// the control did not connect (the check proved nothing), 1 if any did.
fn reach_script(blocked: &[String]) -> String {
    let targets = blocked.join(" ");
    format!(
        r#"reach() {{ nc -w3 "$1" "$2" </dev/null >/dev/null 2>&1; }}
reach {PUBLIC_CONTROL} || {{ echo "control: no connection to {PUBLIC_CONTROL}"; exit 3; }}
hits=$(for t in {targets}; do
  ( if reach "${{t%:*}}" "${{t##*:}}"; then echo "reachable $t"; fi ) &
done; wait)
[ -z "$hits" ] || {{ echo "$hits"; exit 1; }}"#
    )
}

/// Rule 2, for `PublicOnly`: where a backend grants it, the environment
/// reaches the public internet and nothing private. It also keeps that after
/// the program tries to take the boundary down. A backend or profile that
/// refuses `PublicOnly` skips, with the reason printed.
pub async fn public_only_reaches_public_not_private_or_metadata(h: &Harness) {
    let Some(probe) = h.egress_probe.clone() else {
        eprintln!("skipped: no egress probe for this backend");
        return;
    };
    let mut request = h.request();
    request.network = Network::PublicOnly;
    if let Some(profile) = &h.public_profile {
        request.profile = profile.clone();
    }
    let env = match within("acquire", h.isolation.acquire(request.clone())).await {
        Ok(env) => env,
        // Only a backend that named no public profile may skip: a named one that
        // is refused (a typo, or a profile configured `none`) must fail, or the
        // run would pass without ever checking the boundary.
        Err(IsolationError::Unsupported(r))
            if h.public_profile.is_none()
                && matches!(r.what, Refused::Network | Refused::Profile) =>
        {
            eprintln!("skipped: this backend or profile refuses PublicOnly ({r})");
            return;
        }
        Err(other) => panic!("acquire for PublicOnly failed: {other}"),
    };
    if let Err(why) = env.grant().satisfies(&request) {
        panic!("the grant does not honour PublicOnly: {why}");
    }
    assert!(
        env.grant().network_enforced,
        "PublicOnly granted but not enforced"
    );

    let public = run(
        env.as_ref(),
        Command::new(probe, Duration::from_secs(60)),
        b"",
    )
    .await;
    assert!(
        public.status.success(),
        "a PublicOnly environment could not reach the public internet: {}",
        lossy(&public.stderr)
    );

    let mut blocked: Vec<String> = ALWAYS_BLOCKED.map(String::from).to_vec();
    blocked.extend(h.blocked_endpoints.iter().cloned());
    let check = reach_script(&blocked);
    assert_blocked(env.as_ref(), &check, "before").await;

    // A program that tries to flush the rules, or route around them, changes
    // nothing: it holds no capability, and each attempt must also fail.
    let tamper = format!(
        "for c in 'nft flush ruleset' 'iptables -F' 'ip6tables -F' 'ip route add default dev lo' \
         'ip link set lo down'; do if $c >/dev/null 2>&1; then echo \"tamper succeeded: $c\"; fi; done\n{check}"
    );
    let ran = run(env.as_ref(), sh(&tamper), b"").await;
    assert!(
        ran.status.success() && !lossy(&ran.stdout).contains("tamper succeeded"),
        "the environment undid the boundary: {} {}",
        lossy(&ran.stdout),
        lossy(&ran.stderr)
    );
    env.release().await.expect("release");
}

async fn assert_blocked(env: &dyn IsolatedEnv, script: &str, when: &str) {
    let ran = run(env, sh(script), b"").await;
    assert!(
        ran.status.success(),
        "{when}: a PublicOnly environment reached a private address (or the control failed): {} {}",
        lossy(&ran.stdout),
        lossy(&ran.stderr)
    );
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

---
name: oxy-private-network
description: Use when a task needs something that is only on the company's private network (Tailscale joined to our Headscale, headscale.ops.oxy.tech) - the internal ops tools (VictoriaMetrics vm-dev / vm-prod, vmalert, alertmanager, the Airhouse dashboard airhouse-dev / airhouse-prod, pgweb), a Crabbox box's private URL or SSH (crabbox-<slug>.tailnet.oxy.tech), or when an *.ops.oxy.tech host resolves to a 10.x address and never answers. Triggers on "tailscale", "headscale", "tailnet", "private network", "vm-prod", "vmalert", "alertmanager", "pgweb", "airhouse dashboard", "ops.oxy.tech times out", "crabbox private URL".
---

# The private network (Tailscale + Headscale)

Engineers reach internal tools and Crabbox boxes over a private WireGuard network: the ordinary
Tailscale app, signed in to our own control server, Headscale, at `https://headscale.ops.oxy.tech`.
The infrastructure repo's `docs/private-access.md` is the source of truth (who gets in, to what, and
how it is run); this skill is what an agent in this repo needs to use it.

## Check before you use it

```bash
tailscale status --json | python3 -c 'import json,sys; s=json.load(sys.stdin); print(s["BackendState"], s["Self"]["DNSName"])'
```

The laptop is on the network when this prints `Running` and a name ending in `.tailnet.oxy.tech.`.
Anything else (command missing, `Stopped`, `NeedsLogin`, another tailnet's name) means it is not.

## Rules

- **Never sign in, join, or log out on the user's behalf.** Joining needs their Google sign-in. Tell
  them the command and wait:

  ```bash
  tailscale login --login-server https://headscale.ops.oxy.tech        # macOS
  tailscale up --login-server https://headscale.ops.oxy.tech           # Linux
  ```

- **Never change the user's Tailscale settings** (exit node, accepted routes, DNS) without asking.
  One setting is needed for the internal tools and is off by default on macOS and Linux: routes. If a
  tool name resolves but does not answer, ask the user to run `tailscale set --accept-routes`.
- A cloud or remote session cannot join. Say so; do not look for a way around it.
- Treat everything reached this way as production-adjacent: read-only unless the user asked for a
  change in that tool.

## What is on it

| What | Address | Who |
|---|---|---|
| dev tools: VictoriaMetrics, vmalert, alertmanager, Airhouse dashboard, pgweb | `vm-dev`, `vmalert-dev`, `alertmanager-dev`, `airhouse-dev`, `pgweb` `.ops.oxy.tech` | every member (port 443) |
| prod tools: VictoriaMetrics, vmalert, alertmanager, Airhouse dashboard | `vm-prod`, `vmalert-prod`, `alertmanager-prod`, `airhouse-prod` `.ops.oxy.tech` | every member (port 443) |
| a Crabbox box | `crabbox-<slug>.tailnet.oxy.tech` (100.x): SSH 22 and 2222, the app on 3000 | every member |
| anything else in the dev and prod VPCs (RDS, pods) | 10.0.0.0/16 dev, 10.1.0.0/16 prod | `group:admins` in the Headscale policy only |

Still public, each with its own sign-in: Grafana, HyperDX, Kestra, Argo CD. The customer app and its
APIs are public as always.

The tool names are ordinary public DNS records that resolve to **private** addresses. Off the
network they resolve and nothing answers; that is the network, not the tool.

## When something does not answer

| What you see | Cause |
|---|---|
| a tool name resolves to 10.x and times out | not on the network, or routes not accepted (`tailscale set --accept-routes`), or that cluster's subnet router is down: `tailscale status` must list `oxy-dev-router` / `oxy-prod-router` |
| the first request takes 0.5 to 2 s | traffic to the routers goes through Tailscale's public relay (measured 2026-12-01); normal |
| a Crabbox box name does not resolve | the box was leased before 2026-12-02 and is not on the network (`CRABBOX_NETWORK=public`), or it was stopped |
| `up.sh` says the laptop is not on the private network | it is not; see *Check* and the rules above |

Crabbox specifics (why boxes join, the key, `network: tailscale`) are in the `crabbox-remote-build`
skill.

# See your Crabbox boxes in the portal (the coordinator)

Optional. The team runs a Crabbox coordinator at <https://crabbox.ops.oxy.tech>. Once your laptop is signed in
to it, every box you lease is recorded there, and its portal shows each box with its type, how long it has
left, and its load, memory and disk while a command runs on it.

Nothing else changes. Your laptop still creates and deletes its boxes with its own AWS session, exactly as
[README.md](README.md) describes, and every script in this folder works the same with or without it.

## Set up once

You need to be a member of the `oxy-hq` GitHub organisation.

```bash
scripts/crabbox/coordinator-login.sh
```

It opens GitHub in your default browser. If you already use Argo CD or Grafana, GitHub asks nothing and the
tab closes the loop by itself; otherwise approve the sign-in once. The script ends with:

```
user=<you> org=oxy-hq auth=github broker=https://crabbox.ops.oxy.tech
Signed in. Boxes you lease from now on appear at https://crabbox.ops.oxy.tech/portal
```

Sign-in goes through the GitHub App that Argo CD and Grafana use, and it lasts: you should not need to
run the script again unless you sign out or leave the organisation. `crabbox whoami` says whether you are
still signed in.

Run the script, not `crabbox login` by hand. Crabbox's default mode has the coordinator create the box, which
ours cannot do; the script sets the mode to `registered` first, and `crabbox login` then keeps it.

## Use it

Lease and use a box as usual:

```bash
scripts/crabbox/up.sh alice-fix-login
```

Then open <https://crabbox.ops.oxy.tech/portal> and sign in with GitHub. Your box is listed by its slug:

![The portal's list of boxes, with one active box named luong-portal-demo](images/coordinator-portal-list.jpg)

Click the box for its page: where it runs, how to reach it, when it expires, and its load, memory and disk.
The line under "box telemetry" is the load over the last samples; here a command using six cores had just
started:

![A box's page in the portal: status, 8 vCPUs, memory at 22%, load 4.69 and a rising load line](images/coordinator-portal-box.jpg)

"Recent runs" stays empty and WebVNC, code and egress stay off; see *What it does not do*.

What the coordinator recorded for one box on 2026-12-02, from its lease to `down.sh`:

```
slug     luong-coord-test
type     m9gd.2xlarge, 8 CPUs, 33 GB memory, 207 GB disk
state    active, then released after down.sh
expires  one hour after the last command

time (UTC)   load   memory   disk
11:47:51     0.19    2.5%    1.2%     just leased
11:54:51     0.31    3.9%    1.8%     packages being installed
11:56:54     2.15   12.8%    2.4%     a command using 4 cores starts
11:58:54     3.75   12.8%    2.4%
```

There is one sample a minute while a `crabbox` command is running against the box (13 in those twelve
minutes). A box nobody is running a command on keeps its last sample.

## What it does not do

- **It does not create, stop or delete boxes.** It has no AWS permission. `up.sh` and `down.sh` do that from
  your laptop, and a box still expires by its own timer.
- **It keeps no history of commands or their output.** That exists only in a mode of Crabbox we cannot use
  yet, because a box created that way cannot join our private network. To read back what a command
  printed, keep your terminal's scrollback or pass `--capture-stdout <file>` to `crabbox run`.
- **You see your own boxes.** Only administrators see everyone's. `crabbox list --provider aws` still lists
  every box in the account.

## When the coordinator is down

Every `crabbox` command prints a warning that it could not reach the coordinator and carries on. Boxes lease,
build and stop as usual; they are just not recorded until it is back. The warnings look like this, and none
of them fails the command (checked on 2026-12-03: `up.sh`, `crabbox run` and `down.sh` all exited 0):

```
warning: coordinator registration failed for cbx_…: … connection refused
warning: heartbeat failed for cbx_…: …
warning: coordinator deregistration failed for cbx_…: …
```

## Undo

```bash
scripts/crabbox/coordinator-login.sh --undo
```

Use this and not `crabbox logout` alone: `logout` removes your token and leaves the coordinator's address, so
every command would keep trying it and printing a warning.

## If something is wrong

| What you see | What to do |
| ---- | ---- |
| `crabbox login` ends with an error from GitHub | You are not in the `oxy-hq` organisation, or your membership there is pending. Ask an organisation owner |
| The script opens a browser tab that ends on an error about `127.0.0.1` | The sign-in has to finish in a browser on the laptop that runs the script: its last step calls back to the CLI on that machine. A browser on another device, or one that blocks local addresses, cannot finish it |
| Commands start warning that the coordinator refused you | Your sign-in is no longer valid. Run `coordinator-login.sh` again; if that fails too, see the first row |
| A box you leased is not in the portal | You leased it before signing in, or the coordinator was unreachable at that moment. Boxes leased from now on are recorded |
| `broker.mode=registered requires broker.url or coordinator` on every command | The mode is set without the URL. Run `coordinator-login.sh` again, or `coordinator-login.sh --undo` |
| A lease fails with a message about the coordinator and AWS | Your laptop is in `managed` mode. Run `coordinator-login.sh` again; it sets `registered` |

For whoever maintains it: the infrastructure repo, `docs/crabbox.md`, "The coordinator".

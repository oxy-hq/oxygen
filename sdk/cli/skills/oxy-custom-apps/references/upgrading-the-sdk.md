# Upgrading the SDK in many apps

The SDK is compiled into each app's bundle, so a new version reaches an app only
when that app is bumped, rebuilt and published. `oxyc sdk upgrade` does the
repeated part. You do the part that needs judgement: the apps it reports as not
ready.

```bash
oxyc sdk upgrade 2.39.0 --dry-run          # which apps would move, which would not, and why
oxyc sdk upgrade 2.39.0 --json             # do it; exits 9 when an app is not ready
oxyc sdk upgrade 2.39.0 acme/store --json  # one app again, after a fix
```

It opens each app in a browser, so it needs Playwright, and says how to install
it when there is none. Do not reach for `--no-open` to get past that: it is the
only step that notices a page that comes up blank.

It runs each repository's own install, test and build scripts on this machine, as
the person. If the plan names a repository they do not work in, ask before you
run it.

Do not bump apps by hand or write your own loop. The command decides what is in
scope from the deployment, works in its own clones, and compares a failure with
the unchanged code; a loop of yours does none of that.

## The procedure

1. **Dry run, and show the person both lists**: what would move and what is left
   alone. Ask which apps to hold back and pass each as `--skip`. A hold is a
   decision only they know about. Do not infer one, or lift one.
2. **Run it.** With many apps this takes minutes: run it in the background.
3. **For each app that is not ready**, act on its `status`:

   | `status` | What to do |
   | --- | --- |
   | `broken_by_upgrade` | Yours. Read the step's `log`, find what changed in the SDK, fix the app in its `path`. When the step is `open`, a screen is blank or throws; when it is `functions`, one of them no longer bundles. |
   | `failing_before` | It failed before the upgrade too. Report it; do not fix it as part of this. If a step has `new_errors`, those came with the upgrade and are yours. |
   | `failed` | It is not known whether the upgrade did it. Read the `log` and the `before-*` logs beside it, and say what stopped the comparison. A failed install says nothing about the app's code: it is the network, this machine's pnpm, or a rule of the repository such as a release age or an `overrides` entry. Do not edit the app for it; repeat the run, or ask about the rule. |

4. **Look at every picture in `screens.changed`**, of the ready apps too. `before`
   and `after` are the same screen. If the difference is one the SDK's release
   notes explain, say so; if it is not, treat the app as broken by the upgrade.
5. **Run the command again for the apps you fixed.** Your edit is kept and tested,
   committed or not.
6. **Report, then stop.**

## Fixing an app

- Fix the app, not the check. Do not loosen an assertion, skip a test or pin the
  old version to turn a run green. If the new SDK behaves differently on purpose,
  update the test and say that you did.
- The same failure in several apps is probably the SDK's bug. Say so before
  editing every app around it.
- Leave everything else in the clone alone: the diff is the bump, its lockfile and
  the fix. pnpm may add a `minimumReleaseAgeExclude` entry to `pnpm-workspace.yaml`
  for an SDK less than a day old; keep it, and say that it is there.

## What to hand back

One line per app: from and to, its status, and the fix if there was one. Then,
said plainly:

- Apps marked `ready_untested`: only a build stands behind that word.
- Apps with `other_sdks`: a shared package inside them is still on an older SDK.
  Say which one, and which other apps use it, before you move it.
- Apps with `unreleased_files` above 0: publishing the upgrade also ships work
  that is on the default branch and not live yet. The person has to know which.
- Screens that changed, with the folder of their pictures, and whether you can
  explain each change.
- Steps with `failed_once`: they passed at the second try. Quote what they said.
- What was not checked. The screens were opened with no data, nothing was
  clicked, functions were bundled and not called, and a difference as small as one
  icon is not listed. Name the apps with `screens.not_opened` above 0,
  `screens.unjudged` entries or `screens: null`.

## Where to stop

The command publishes nothing, and neither do you unless the person asks. When
they do, commit and open one pull request per repository, and publish each app
as a **draft** (`oxyc publish` without `--promote`). Check first what a merge
does in that repository: some publish to production when `main` moves.

An app that keeps `package-lock.json` is installed with pnpm all the same, so its
own lockfile still names the old SDK. Run `npm install` in its `path`, and leave
the new `pnpm-lock.yaml` out of the commit.

**Never promote.** A person looks at the draft and moves production.

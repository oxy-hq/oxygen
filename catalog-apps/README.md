# Built-in apps

Apps Oxy builds once and installs into every org (`internal-docs/catalog-apps.md` §2.6).
Each directory here is one catalog app: an ordinary custom-app bundle (`oxy-app.json`,
its page, `functions/`, `migrations/`), published to the org that holds Oxy's catalog
apps and installed into the others.

| App | What it is |
| --- | --- |
| [`people`](./people) | Employee records around the org's own people, places and positions |

## What belongs here

An app every org should have, kept the same for all of them. It reads the org's
directory (`ctx.org`) and keeps what it owns in its own store, one per org. Orgs
change rows, not columns: no per-org code, no per-org data flow.

## Shipping one

1. Each app is its own pnpm project (its own `package.json` and lockfile, outside the repo's
   workspace). A pull request typechecks, tests and builds it; merged to `main`, CI
   (`.github/workflows/catalog-apps.yaml`) publishes every app that changed, as a draft.
2. Promote it (`oxyc promote <org>/<app>` or the app's console). Production moving is
   what brings every install's store to the new migrations.
3. On the admin console's **Catalog** page, list it once, then turn on **Default** to
   install it into every org, or install it into one. An org's store is provisioned
   there too (**Provision**); until then the app shows that it is being set up.

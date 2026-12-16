# oxy-cameras

Camera fleet domain crate. Owns:

- **Postgres entities + migrator** for the `Fleet` aggregate
  (Site → EdgeBox, Site → Camera).
- **The services behind the control-plane HTTP routes** (`/control/*`,
  consumed by edge workers, and the operator UI's). The axum routes
  themselves live in `oxy-api-cameras` (`crates/cameras/api`), with
  the router smoke tests and the domain's adapters.
- **Service layer** — registration, config fetch, event ingest,
  zone PATCH, UniFi onboarding.
- **Airhouse-side DDL** for the high-volume time-series tables
  (camera_events / *_health / compliance_reports); created per-tenant
  by `TenantProvisioner`.
- **Per-device JWT auth middleware**.

## Where things go

| Concern | Location |
|---|---|
| SeaORM entities | `entities/{sites,edge_boxes,cameras,device_registry,device_claims}.rs` |
| Per-domain migrator | `migration.rs` → `seaql_migrations_cameras` |
| Postgres business logic | `src/service/` |
| Airhouse ingest + DDL | `src/airhouse/` |
| Axum routes (mounted by oxy-server) | `crates/cameras/api/src/routes/` (`oxy-api-cameras`) |
| Per-device JWT auth | `src/auth/` |
| Vendor onboarding logic | `src/service/onboarding.rs` (reads UniFi through `ports::unifi`) |
| Driven ports (infra the domain needs) | `src/ports/` — adapters in `oxy-api-cameras` |

## Dependency rules

- **Allowed**: `oxy-shared`, `sea-orm`, `axum`, plus whatever the
  existing platform crates use (`reqwest`, `serde`, etc.).
- **Infrastructure crates go through a port** (`src/ports/`), never a
  dependency: UniFi is `ports::unifi` (adapter `oxy_api_cameras::unifi`),
  the Airhouse tenant `ports::airhouse` (adapter `oxy_api_cameras::airhouse`),
  and the org's secret store (UniFi API key, Slack bot token) is the
  kernel's shared port `oxy_shared::org_secrets::OrgSecretStore`
  (implemented by `oxy_platform::secrets::PlatformOrgSecretStore`).
  Services take the port as a required argument; the routes get it from a
  layer, the loops from `spawn`. The crate names no infrastructure crate: a
  domain core and infrastructure are both T1, so the tier check refuses it.
- **Device secrets are sealed through the kernel port**
  (`entity::platform_db::PlatformDb`, installed by `oxy-server` at boot), not
  `oxy-platform`: see `src/secrets.rs`. Nothing installed fails closed, so a
  test binary that seals or opens one must install
  `oxy_platform::ProcessPlatformDb` (the shared harness's `fresh_db` does).
  `oxy-platform` is a dev-dependency only, for that and the parity test.
  `seal` and `open` take the `device_id`: a `0x02` secret is bound to it
  (`entity::platform_db::binding`), so it never opens as another device's.
- **Forbidden**: imports from `agentic-*` (per
  `backend-architecture.md` — platform crates never import agentic).
- **Cross-aggregate refs**: `sites.workspace_id` is a loose `Uuid`
  column with no FK constraint (per `domain-boundaries.md` P3).
  Application code cleans up cross-aggregate state.

## Data split — Postgres vs Airhouse

| Table | Where | Why |
|---|---|---|
| `sites` | Postgres | Slow-changing config, references `workspaces` (loose) |
| `edge_boxes` | Postgres | Slow-changing config |
| `cameras` | Postgres | Config-heavy (name, vendor IDs, zones_json) |
| `device_registry` | Postgres | Per-device HMAC secret — must be in app DB |
| `device_claims` | Postgres | Operator-claimed device ↔ edge_box mapping |
| `camera_events` | Airhouse | High-volume time-series (~216M/day at scale) |
| `camera_health` | Airhouse | High-volume time-series |
| `box_health` | Airhouse | Moderate time-series |
| `camera_compliance_reports` | Airhouse | Analytics access pattern |

Writes to Airhouse go through the `ports::airhouse` port; its adapter mints
per tenant with `AirhouseTokenBroker.mint_for_system(workspace_id,
SystemPurpose::EdgeIngest)` — no Airhouse credentials on the edge. The SQL
literal helpers are the kernel's (`oxy_shared::ducklake_sql`).

## Reference

- [`internal-docs/video-processing-fleet-architecture.md`](../../../internal-docs/video-processing-fleet-architecture.md)
- [`internal-docs/domain-boundaries.md`](../../../internal-docs/domain-boundaries.md)
- [`internal-docs/airhouse-integration.md`](../../../internal-docs/airhouse-integration.md)

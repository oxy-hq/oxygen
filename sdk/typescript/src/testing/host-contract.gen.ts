// GENERATED: do not edit. The host's Rust source is the truth and this file is
// rendered from it by `host_contract_gen.rs` in
// crates/custom-apps/host/src/. A unit test
// there fails when this file is stale; `just gen-host-contract` rewrites it.

/** Every name the host pages an op under: the registry's closed list, in its order. */
export const HOST_OPS = [
  "query",
  "query_stream",
  "fetch",
  "semantic.query",
  "airway.run",
  "warehouse.insert",
  "warehouse.exec",
  "warehouse.upsert",
  "warehouse.query",
  "tx.begin",
  "tx.begin_oltp",
  "tx.query",
  "tx.exec",
  "tx.commit",
  "tx.rollback",
  "oltp.query",
  "oltp.exec",
  "airhouse.query",
  "airhouse.exec",
  "airhouse.append",
  "storage.getUploadUrl",
  "storage.getDownloadUrl",
  "storage.put",
  "storage.get",
  "storage.head",
  "storage.list",
  "storage.delete",
  "storage.copy",
  "secrets.set",
  "email.send",
  "notify",
  "org.people",
  "org.places",
  "org.assignments",
  "platform.facts",
  "math.simulate",
  "math.optimize",
  "math.run",
  "math.latestRun",
  "math.detail",
  "math.liveParameters",
  "math.setLiveParameters",
  "oxygen.frontline.devices.list",
  "oxygen.frontline.devices.create",
  "oxygen.frontline.devices.reissueLink",
  "oxygen.frontline.devices.revoke",
  "oxygen.sourceUploads.report",
  "events.publish",
  "tx.publish",
  "apps.call",
  "apps.send",
  "events.changes",
  "llm.complete",
  "tasks.enqueue",
  "tasks.hold",
  "tasks.release",
  "tasks.held"
] as const;

/** Each `FunctionCapabilities` gate field and the ops the broker refuses without it. */
export const GATE_OPS = {
  airhouse: ["airhouse.query", "airhouse.exec", "airhouse.append", "events.changes"],
  calls: ["apps.call", "apps.send"],
  customer_warehouse_writes: ["warehouse.insert", "warehouse.exec", "warehouse.upsert", "tx.begin"],
  decisions: ["math.simulate", "math.optimize", "math.run", "math.latestRun", "math.detail", "math.liveParameters", "math.setLiveParameters"],
  email_send: ["email.send"],
  events: ["events.publish", "tx.publish"],
  frontline_devices: ["oxygen.frontline.devices.list", "oxygen.frontline.devices.create", "oxygen.frontline.devices.reissueLink", "oxygen.frontline.devices.revoke"],
  llm: ["llm.complete"],
  notify_kinds: ["notify"],
  oltp: ["tx.begin_oltp", "oltp.query", "oltp.exec"],
  org_read: ["org.people", "org.places", "org.assignments"],
  platform_facts: ["platform.facts"],
  secrets_write: ["secrets.set"],
  source_uploads: ["oxygen.sourceUploads.report"],
  storage_read: ["storage.getDownloadUrl", "storage.get", "storage.head", "storage.list", "storage.copy"],
  storage_write: ["storage.getUploadUrl", "storage.put", "storage.delete", "storage.copy"]
} as const;

/** Limits the host enforces, read from its constants. */
export const HOST_LIMITS = {
  fetchMaxBytes: 10485760,
  maxOpenTransactions: 4,
  reservedNotifyKindPrefix: "oxy.",
  maxNotifyThreadChars: 128,
  maxSchemaNameLen: 56,
  maxTaskKeyChars: 200,
  maxTaskRefChars: 200,
  maxTaskDelaySeconds: 86400,
  maxTaskEnqueuesPerInvocation: 8,
  maxLiveTasks: 16,
  minTaskRunEnqueueDelaySeconds: 5,
  maxHoldReasonChars: 200,
  minHoldSeconds: 60,
  maxHoldSeconds: 604800
} as const;

/** How each engine a test database can be names itself, and whether it parses `ON CONFLICT`. */
export const DIALECT_FACTS = {
  clickhouse: { name: "ClickHouse", parsesOnConflict: false },
  postgres: { name: "PostgreSQL", parsesOnConflict: true },
  duckdb: { name: "DuckDB", parsesOnConflict: true }
} as const;

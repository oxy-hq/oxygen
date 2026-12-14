import { describe, expect, it } from "vitest";
import { isSystemSource, sourceTypeToJobType, targetKindToJobType } from "./constants";

describe("sourceTypeToJobType", () => {
  it("files a scan and the Slack post it queues under the same job type", () => {
    expect(sourceTypeToJobType("monitor_scan")).toBe("monitor");
    expect(sourceTypeToJobType("anomaly_notify")).toBe("monitor");
  });

  // Insights delivery exists because the workspace's own file asked for it, so
  // it keeps its job-type badge instead of the one for platform daemons.
  it("does not treat insights delivery as a system daemon", () => {
    expect(isSystemSource("anomaly_notify")).toBe(false);
    expect(isSystemSource("preagg_cycle")).toBe(true);
  });

  // The relay is the platform moving an org's events; it is nobody's job.
  it("treats the app events relay as a system daemon", () => {
    expect(isSystemSource("app_events_relay")).toBe(true);
  });

  // The table tracker reads a watched table's changes and publishes events.
  it("treats the table tracker as a system daemon", () => {
    expect(isSystemSource("app_table_watch")).toBe(true);
  });

  // The change stream relay ships an org's captured OLTP changes to Airhouse.
  it("treats the change stream relay as a system daemon", () => {
    expect(isSystemSource("oltp_changes_relay")).toBe(true);
  });

  // A build's checks, what follows a failed production check, and the
  // model's notes on the checks are the platform's work on a custom app.
  it("treats the promote checks' three tasks as system daemons", () => {
    for (const kind of [
      "custom_app_build_checks",
      "custom_app_production_check_failed",
      "custom_app_build_checks_ai",
      "custom_app_replay_forget"
    ]) {
      expect(isSystemSource(kind), kind).toBe(true);
    }
  });

  it("files a chunked backfill's drive under ELT with the runs it seeds", () => {
    expect(sourceTypeToJobType("airway_backfill_range")).toBe("elt");
    expect(isSystemSource("airway_backfill_range")).toBe(false);
  });

  // A health check runs no model. Filed as an agent run, it filled the Agent
  // lane of the Overview every ten minutes while its schedule's slots were
  // looked for in the DAG lane.
  it("files a health check, and its schedule, under monitor", () => {
    expect(sourceTypeToJobType("health_eval_workspace")).toBe("monitor");
    expect(targetKindToJobType("health_eval")).toBe("monitor");
  });

  it("falls back to an agent run for a source it does not know", () => {
    expect(sourceTypeToJobType("something_new")).toBe("agent");
    expect(sourceTypeToJobType(null)).toBe("agent");
  });
});

// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it } from "vitest";
import { healthReport } from "@/pages/admin/AdminHome/findings";
import { WorkspaceTable } from "@/pages/admin/AdminWorkspaceHealth/components/WorkspaceTable";
import { groupStale } from "@/pages/admin/AdminWorkspaceHealth/groupByCause";
import type { WorkspaceHealthEntry } from "@/services/api/workspaceHealth";
import {
  classifyHealth,
  countByClass,
  HEALTH_CLASS,
  type HealthClass,
  healthPill,
  isUnhealthyNow,
  needsAttention
} from "./workspaceHealthTone";

/**
 * Every surface that shows a workspace's health, against every class, in one table.
 *
 * Three review rounds in a row found a surface that had not learned the newest state
 * (opted-out drawn as amber "stale" in the table; "All 0 workspaces healthy" on Home),
 * because each surface re-derived it. They now all read `classifyHealth`; this table is
 * what keeps a sixth class, or a seventh surface, from drifting again.
 */
const NOW = Date.now();
const MIN = 60_000;

const row = (status: WorkspaceHealthEntry["status"], over: Partial<WorkspaceHealthEntry>) =>
  ({
    workspace_id: `w-${status}-${JSON.stringify(over)}`,
    workspace_name: "W",
    org_name: "O",
    status,
    reasons: status === "healthy" ? [] : ["it broke"],
    dimensions: [],
    signals: null,
    reconciliation: [],
    smoke: [],
    smoke_probes: [],
    last_smoke_at: null,
    changed_at: null,
    checked_at: new Date(NOW - MIN).toISOString(),
    schedule_enabled: true,
    interval_secs: 3600,
    ...over
  }) as WorkspaceHealthEntry;

const AUGUST = "2026-08-31T10:24:36Z";

type Case = {
  ws: WorkspaceHealthEntry;
  cls: HealthClass;
  attention: boolean;
  pill: { tone: string; label: string };
  unhealthyNow: boolean;
  /** `groupStale`: a current verdict, or the stale group it lands in. */
  group: "current" | HealthClass;
  /** Home's health source for a fleet of just this row: the finding it raises, or its all-clear. */
  home: { finding: string } | { ok: RegExp };
};

const CASES: Case[] = [
  {
    ws: row("healthy", {}),
    cls: "healthy",
    attention: false,
    pill: { tone: "ok", label: "healthy" },
    unhealthyNow: false,
    group: "current",
    home: { ok: /^All 1 workspace healthy · checked 1m ago\.$/ }
  },
  {
    ws: row("unhealthy", {}),
    cls: "failing",
    attention: true,
    pill: { tone: "danger", label: "unhealthy" },
    unhealthyNow: true,
    group: "current",
    home: { finding: "health-attention" }
  },
  {
    ws: row("healthy", { checked_at: AUGUST, schedule_enabled: true }),
    cls: "not_running",
    attention: true,
    pill: { tone: "warn", label: "stale" },
    unhealthyNow: false,
    group: "not_running",
    home: { finding: "health-stale" }
  },
  {
    ws: row("degraded", { checked_at: AUGUST, schedule_enabled: null }),
    cls: "unscheduled",
    attention: true,
    pill: { tone: "warn", label: "stale" },
    unhealthyNow: false,
    group: "unscheduled",
    home: { finding: "health-stale" }
  },
  {
    // Checks off in config.yml: absent, however bad the frozen verdict.
    ws: row("unhealthy", { checked_at: AUGUST, schedule_enabled: false }),
    cls: "opted_out",
    attention: false,
    pill: { tone: "muted", label: "opted out" },
    unhealthyNow: false,
    group: "opted_out",
    home: { ok: /^No workspace is being checked · 1 opted out\.$/ }
  }
];

describe("one health class, read the same by every surface", () => {
  afterEach(cleanup);

  for (const c of CASES) {
    describe(c.cls, () => {
      it("is classified, and counted, as that class", () => {
        expect(classifyHealth(c.ws, NOW)).toBe(c.cls);
        expect(countByClass([c.ws], NOW)[c.cls]).toBe(1);
      });

      it("asks for attention (rail badge, Need attention KPI) only if it should", () => {
        expect(needsAttention(c.ws, NOW)).toBe(c.attention);
        expect(HEALTH_CLASS[c.cls].attention).toBe(c.attention);
        expect(isUnhealthyNow(c.ws, NOW)).toBe(c.unhealthyNow);
      });

      it("is drawn as the same pill wherever a pill is drawn", () => {
        expect(healthPill(c.ws, NOW)).toEqual(c.pill);
      });

      it("lands in the same group on the cause view", () => {
        const { current, stale } = groupStale([c.ws], NOW);
        const got = current.length === 1 ? "current" : stale[0]?.stale;
        expect(got).toBe(c.group);
      });

      it("is reported the same way on Home", () => {
        const r = healthReport({ data: { workspaces: [c.ws] } }, NOW);
        if ("finding" in c.home) expect(r.findings.map((f) => f.id)).toEqual([c.home.finding]);
        else {
          expect(r.findings).toEqual([]);
          expect(r.ok).toMatch(c.home.ok);
        }
      });

      it("reads as that pill in the by-workspace table", () => {
        render(
          <MemoryRouter>
            <WorkspaceTable workspaces={[c.ws]} />
          </MemoryRouter>
        );
        expect(screen.getByTestId("workspace-health-status-badge").textContent).toContain(
          c.pill.label
        );
      });
    });
  }
});

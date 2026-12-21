// @vitest-environment jsdom

import { cleanup, render, screen, within } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ACME, POKEHOUSE, query } from "../../monitorFixtures";
import { FinishedTable } from "./FinishedTable";

// The Finished column is "5 min ago": pin the clock, and only the clock.
beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date("2026-12-04T18:00:00Z"));
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const renderTable = (rows: Parameters<typeof FinishedTable>[0]["rows"], id = "slow") =>
  render(
    <MemoryRouter>
      <FinishedTable rows={rows} showTenant emptyTitle='None.' id={id} />
    </MemoryRouter>
  );

const t = (id: string) => screen.getByTestId(id);
const headers = () => screen.getAllByRole("columnheader").map((h) => h.textContent);

const FIGURES = {
  bytes_read: 702_988,
  read_requests: 3,
  rows_scanned: 99_999,
  cpu_seconds: 0.01,
  peak_memory_bytes: 5_900_000,
  peak_temp_bytes: 0
};

describe("a list from an engine that sends no cost figures", () => {
  const rows = [
    { ...query(), ...POKEHOUSE },
    { ...query({ query_id: "99aa", elapsed_ms: 1_500, outcome: "timeout" }), ...ACME }
  ];

  it("is the table it always was: the same columns, and no column of dashes", () => {
    renderTable(rows);
    expect(headers()).toEqual([
      "Finished",
      "Tenant",
      "Elapsed",
      "Queue wait",
      "Lock wait",
      "Rows",
      "Outcome",
      "Statement",
      "Pod"
    ]);
    for (const id of ["data-read", "cpu", "from-cache", "cost-detail"]) {
      expect(screen.queryByTestId(`admin-airhouse-monitor-slow-${id}`)).toBeNull();
    }
    expect(screen.queryByText("Data read")).toBeNull();
  });

  it("each row has exactly the cells it had", () => {
    renderTable(rows);
    const first = within(t("admin-airhouse-monitor-slow")).getAllByRole("row")[1];
    expect(within(first).getAllByRole("cell")).toHaveLength(headers().length);
  });
});

describe("a list with cost figures", () => {
  it("adds Data read and CPU time after Rows, and shows each as a human figure", () => {
    renderTable([{ ...query(FIGURES), ...POKEHOUSE }]);
    expect(headers()).toEqual([
      "Finished",
      "Tenant",
      "Elapsed",
      "Queue wait",
      "Lock wait",
      "Rows",
      "Data read",
      "CPU time",
      "Outcome",
      "Statement",
      "Pod"
    ]);
    expect(t("admin-airhouse-monitor-slow-data-read").textContent).toBe("686.5 KiB");
    expect(t("admin-airhouse-monitor-slow-cpu").textContent).toBe("10 ms");
  });

  it("puts the rest under the statement, only what was sent, with a measured zero kept", () => {
    renderTable([{ ...query(FIGURES), ...POKEHOUSE }]);
    expect(t("admin-airhouse-monitor-slow-cost-detail").textContent).toBe(
      "Storage requests 3 · Rows scanned 99,999 · Peak memory 5.6 MiB · Spilled to disk 0 B"
    );
  });

  it("a row the engine sent no figures for gets dashes, not zeros, and no detail line", () => {
    renderTable([
      { ...query(FIGURES), ...POKEHOUSE },
      { ...query({ query_id: "99aa", elapsed_ms: 1_500 }), ...ACME }
    ]);
    const cells = screen.getAllByTestId("admin-airhouse-monitor-slow-data-read");
    expect(cells.map((c) => c.textContent)).toEqual(["686.5 KiB", "—"]);
    expect(
      screen.getAllByTestId("admin-airhouse-monitor-slow-cpu").map((c) => c.textContent)
    ).toEqual(["10 ms", "—"]);
    expect(screen.getAllByTestId("admin-airhouse-monitor-slow-cost-detail")).toHaveLength(1);
  });

  it("marks a result served from the cache, with its measured zeros", () => {
    renderTable([
      {
        ...query({ bytes_read: 0, cpu_seconds: 0, from_cache: true, served_from: "cache" }),
        ...POKEHOUSE
      }
    ]);
    expect(t("admin-airhouse-monitor-slow-data-read").textContent).toBe("0 Bfrom cache");
    expect(t("admin-airhouse-monitor-slow-from-cache").textContent).toBe("from cache");
    expect(t("admin-airhouse-monitor-slow-cpu").textContent).toBe("0 ms");
  });

  it("a row that ran does not say from cache", () => {
    renderTable([{ ...query(FIGURES), ...POKEHOUSE }]);
    expect(screen.queryByTestId("admin-airhouse-monitor-slow-from-cache")).toBeNull();
  });

  it("a from_cache of false is not a mark: only a result the cache answered says so", () => {
    renderTable([{ ...query({ ...FIGURES, from_cache: false }), ...POKEHOUSE }]);
    expect(screen.queryByTestId("admin-airhouse-monitor-slow-from-cache")).toBeNull();
  });

  it("a failed statement keeps its outcome and shows the figures it has", () => {
    renderTable(
      [
        {
          ...query({ outcome: "timeout", error_class: "statement_timeout", cpu_seconds: 4 }),
          ...POKEHOUSE
        }
      ],
      "failed"
    );
    expect(t("admin-airhouse-monitor-failed-cpu").textContent).toBe("4.0 s");
    expect(t("admin-airhouse-monitor-failed-data-read").textContent).toBe("—");
    expect(screen.getByText("statement_timeout")).toBeTruthy();
  });
});

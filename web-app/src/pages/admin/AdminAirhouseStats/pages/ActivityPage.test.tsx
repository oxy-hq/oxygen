// @vitest-environment jsdom

import { cleanup, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { activity, failed, ok } from "../monitorFixtures";
import { renderMonitor, serve } from "../monitorTestHarness";

vi.mock("@/services/api/airhouseMonitor");

afterEach(cleanup);

const PATH = "/admin/airhouse/stats/activity";

describe("Activity", () => {
  it("shows the held write locks first, then the running statements", async () => {
    serve();
    renderMonitor(PATH);
    const locks = await screen.findByTestId("admin-airhouse-monitor-write-locks");
    const lists = screen.getByTestId("admin-airhouse-monitor-activity-lists");
    expect(locks.compareDocumentPosition(lists) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    const row = screen.getByTestId("admin-airhouse-monitor-write-lock-oxy-ws-pokehouse");
    expect(row.textContent).toContain("Poke House / prod");
    expect(row.textContent).toContain("4 min 10 s");
    expect(row.textContent).toContain("svc_app");
    expect(row.textContent).toContain("idle in transaction");
    expect(row.textContent).toContain("airhouse-dp-0");
    expect(
      within(row).getByTestId("admin-airhouse-monitor-write-lock-oxy-ws-pokehouse-held").className
    ).toContain("text-status-error");
    expect(
      within(row)
        .getByTestId("admin-airhouse-monitor-tenant-link-oxy-ws-pokehouse")
        .getAttribute("href")
    ).toBe("/admin/airhouse/stats/tenants/oxy-ws-pokehouse");
    // Running is the default view.
    const running = screen.getByTestId("admin-airhouse-monitor-running");
    expect(running.textContent).toContain("waiting for write lock");
    expect(running.textContent).toContain("queued");
  });

  it("says no write lock is held, in one line", async () => {
    serve({ activity: activity({ write_locks: [] }) });
    renderMonitor(PATH);
    expect(
      (await screen.findByTestId("admin-airhouse-monitor-write-locks-empty")).textContent
    ).toBe("No write lock is held.");
  });

  it("colours the held time only when a writer waits and it is over a minute", async () => {
    const [lock] = activity().write_locks;
    serve({
      activity: activity({
        write_locks: [
          { ...lock, held_ms: 90_000, waiting: 0 },
          { ...lock, tenant_id: "oxy-ws-b", held_ms: 30_000, waiting: 3 }
        ]
      })
    });
    renderMonitor(PATH);
    const held = await screen.findByTestId(
      "admin-airhouse-monitor-write-lock-oxy-ws-pokehouse-held"
    );
    expect(held.className).not.toContain("text-status-error");
    expect(
      screen.getByTestId("admin-airhouse-monitor-write-lock-oxy-ws-b-held").className
    ).not.toContain("text-status-error");
  });

  it("selects the list from ?view=", async () => {
    serve();
    renderMonitor(`${PATH}?view=failed`);
    const failedTable = await screen.findByTestId("admin-airhouse-monitor-failed");
    expect(failedTable.textContent).toContain("statement_timeout");
    expect(failedTable.textContent).toContain("timeout");
    expect(screen.queryByTestId("admin-airhouse-monitor-running")).toBeNull();
    expect(screen.getByTestId("admin-airhouse-monitor-view-note").textContent).toContain(
      "Literal values are replaced by ?."
    );
  });

  it("switches view through the URL, and says the slow threshold once", async () => {
    serve();
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-running");
    await userEvent.click(screen.getByRole("button", { name: /^Slow/ }));
    expect(screen.getByTestId("location").textContent).toBe(`${PATH}?view=slow`);
    expect(screen.getByTestId("admin-airhouse-monitor-slow")).toBeTruthy();
    expect(screen.getByTestId("admin-airhouse-monitor-view-note").textContent).toContain(
      "The 100 slowest statements that took 1.0 s or longer, last hour."
    );
    await userEvent.click(screen.getByRole("button", { name: /^Most total time/ }));
    const top = screen.getByTestId("admin-airhouse-monitor-top");
    expect(top.textContent).toContain("10 min 0 s");
  });

  it("says on each capped tab that a list of 100 may have more behind it", async () => {
    serve();
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-running");
    for (const [tab, text] of [
      [/^Slow/, "The 100 slowest"],
      [/^Failed/, "The 100 newest"],
      [/^Most total time/, "The 100 statements with the most total time"]
    ] as const) {
      await userEvent.click(screen.getByRole("button", { name: tab }));
      const note = screen.getByTestId("admin-airhouse-monitor-view-note").textContent;
      expect(note).toContain(text);
      expect(note).toContain("may have more behind it");
      expect(note).not.toContain("cut at their limit");
    }
  });

  it("draws an unknown wait, holder and statement as a dash, never 0 ms", async () => {
    const base = activity();
    serve({
      activity: activity({
        write_locks: [
          {
            ...base.write_locks[0],
            holder: { ...base.write_locks[0].holder, user: null },
            longest_wait_ms: null
          }
        ],
        running: [{ ...base.running[0], user: null, op: null, statement: null }]
      })
    });
    renderMonitor(PATH);
    const lock = await screen.findByTestId("admin-airhouse-monitor-write-lock-oxy-ws-pokehouse");
    expect(lock.textContent).not.toContain("0 ms");
    const cells = [...lock.querySelectorAll("td")].map((td) => td.textContent);
    expect(cells[2]).toContain("—");
    expect(cells[4]).toBe("—");
    const running = screen.getByTestId("admin-airhouse-monitor-running");
    expect(running.textContent).not.toContain("null");
    expect(within(running).getAllByText("—").length).toBeGreaterThanOrEqual(3);
  });

  it("draws each total's share of the largest as a bar length", async () => {
    serve();
    renderMonitor(`${PATH}?view=top`);
    const top = await screen.findByTestId("admin-airhouse-monitor-top");
    const bars = [...top.querySelectorAll<HTMLElement>("div.bg-foreground")];
    expect(bars.map((b) => b.style.width)).toEqual(["100%", "25%"]);
  });

  it("expands a clamped statement to its whole text on a click", async () => {
    const long = `select ${"a, ".repeat(120)}z from t where x = ?`;
    const base = activity();
    serve({ activity: activity({ running: [{ ...base.running[0], statement: long }] }) });
    renderMonitor(PATH);
    const text = await screen.findByTestId("admin-airhouse-monitor-statement");
    expect(text.getAttribute("aria-expanded")).toBe("false");
    expect(text.className).toContain("line-clamp-2");
    expect(text.textContent).toBe(long);
    await userEvent.click(text);
    expect(text.getAttribute("aria-expanded")).toBe("true");
    expect(text.className).toContain("whitespace-pre-wrap");
    expect(text.className).not.toContain("line-clamp-2");
  });

  it("says the pods were not read instead of 'no write lock is held'", async () => {
    serve({
      activity: activity({
        sources: { pods: failed("no pod answered") },
        write_locks: [],
        running: [],
        slow: [],
        failed: [],
        top: []
      })
    });
    renderMonitor(PATH);
    expect(
      (await screen.findByTestId("admin-airhouse-monitor-activity-not-read")).textContent
    ).toBe("Activity not read. no pod answered");
    expect(screen.queryByTestId("admin-airhouse-monitor-write-locks-empty")).toBeNull();
    expect(screen.queryByTestId("admin-airhouse-monitor-running-empty")).toBeNull();
  });

  it("says nothing is running when the pods answered and nothing is", async () => {
    serve({ activity: activity({ sources: { pods: ok }, running: [] }) });
    renderMonitor(PATH);
    expect(await screen.findByTestId("admin-airhouse-monitor-running-empty")).toBeTruthy();
  });
});

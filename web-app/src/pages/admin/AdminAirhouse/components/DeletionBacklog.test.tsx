// @vitest-environment jsdom

import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import type { AirhouseFleet, PendingRemoval } from "@/services/api/airhouseAdmin";
import { DeletionBacklog } from "./DeletionBacklog";

const NOW = new Date("2026-12-20T12:00:00Z");

const removal = (over: Partial<PendingRemoval> = {}): PendingRemoval => ({
  tenant_id: "oxy-ws-gone",
  workspace_id: "w-1",
  has_service_account: true,
  waiting_since: "2026-12-17T12:00:00Z",
  attempts: 0,
  next_attempt_at: "2026-12-20T11:00:00Z",
  last_error: null,
  ...over
});

const fleet = (over: Partial<AirhouseFleet> = {}): AirhouseFleet => ({
  rows: [],
  truncated: { unprovisioned: false, provisioned: false },
  ...over
});

afterEach(cleanup);

describe("DeletionBacklog", () => {
  it("shows nothing when nothing waits", () => {
    render(<DeletionBacklog fleet={fleet({ removals: { rows: [], total: 0 } })} now={NOW} />);
    expect(screen.queryByTestId("admin-airhouse-removals")).toBeNull();
  });

  it("shows nothing to a caller who was sent no backlog (a bounded grant)", () => {
    render(<DeletionBacklog fleet={fleet({ removals: null })} now={NOW} />);
    expect(screen.queryByTestId("admin-airhouse-removals")).toBeNull();
    expect(screen.queryByTestId("admin-airhouse-removals-error")).toBeNull();
  });

  it("shows nothing for a server that does not send the field", () => {
    render(<DeletionBacklog fleet={fleet()} now={NOW} />);
    expect(screen.queryByTestId("admin-airhouse-removals")).toBeNull();
  });

  it("says when the backlog could not be read, rather than showing none", () => {
    render(
      <DeletionBacklog
        fleet={fleet({ removals: null, removals_error: "Could not read the deletion backlog." })}
        now={NOW}
      />
    );
    expect(screen.getByTestId("admin-airhouse-removals-error").textContent).toBe(
      "Could not read the deletion backlog."
    );
    expect(screen.queryByTestId("admin-airhouse-removals")).toBeNull();
  });

  it("summarizes the count, the failures and the oldest wait", () => {
    render(
      <DeletionBacklog
        fleet={fleet({
          removals: {
            rows: [
              removal({ last_error: "Airhouse answered 502", attempts: 4 }),
              removal({ tenant_id: "b" })
            ],
            total: 2
          }
        })}
        now={NOW}
      />
    );
    expect(screen.getByTestId("admin-airhouse-removals-summary").textContent).toBe(
      "2 waiting to be deleted · 1 failing · oldest 3 d"
    );
    expect(screen.getByTestId("admin-airhouse-removals-toggle").className).toContain(
      "text-destructive"
    );
  });

  it("is not alarming when the removals are only waiting", () => {
    render(
      <DeletionBacklog fleet={fleet({ removals: { rows: [removal()], total: 1 } })} now={NOW} />
    );
    expect(screen.getByTestId("admin-airhouse-removals-toggle").className).not.toContain(
      "text-destructive"
    );
  });

  it("lists each tenant with its wait, tries and error once opened", async () => {
    render(
      <DeletionBacklog
        fleet={fleet({
          removals: {
            rows: [
              removal({ tenant_id: "oxy-ws-a", attempts: 4, last_error: "Airhouse answered 502" }),
              removal({ tenant_id: "oxy-ws-b", waiting_since: "2026-12-20T11:00:00Z" })
            ],
            total: 2
          }
        })}
        now={NOW}
      />
    );
    expect(screen.queryByTestId("admin-airhouse-removals-table")).toBeNull();
    await userEvent.click(screen.getByTestId("admin-airhouse-removals-toggle"));
    const rows = screen.getAllByTestId("admin-airhouse-removal");
    expect(rows.map((r) => r.getAttribute("data-state"))).toEqual(["failing", "waiting"]);
    expect(within(rows[0]).getByText("oxy-ws-a")).toBeTruthy();
    expect(within(rows[0]).getByText("3 d")).toBeTruthy();
    expect(within(rows[0]).getByText("Airhouse answered 502")).toBeTruthy();
    expect(within(rows[1]).getByText("1 h")).toBeTruthy();
    expect(screen.queryByTestId("admin-airhouse-removals-partial")).toBeNull();
  });

  it("clamps a long error to two lines and opens the whole of it on a click", async () => {
    const long = `airhouse: 503 ${"x".repeat(400)} end-of-message`;
    render(
      <DeletionBacklog
        fleet={fleet({ removals: { rows: [removal({ last_error: long })], total: 1 } })}
        now={NOW}
      />
    );
    await userEvent.click(screen.getByTestId("admin-airhouse-removals-toggle"));
    const error = screen.getByTestId("admin-airhouse-removal-error");
    expect(error.textContent).toBe(long);
    expect(error.className).toContain("line-clamp-2");
    expect(error.className).toContain("font-mono");
    await userEvent.click(error);
    expect(error.className).not.toContain("line-clamp-2");
    expect(error.className).toContain("whitespace-pre-wrap");
    expect(error.textContent).toBe(long);
  });

  it("shows a dash, not a control, for a removal that has not failed", async () => {
    render(
      <DeletionBacklog fleet={fleet({ removals: { rows: [removal()], total: 1 } })} now={NOW} />
    );
    await userEvent.click(screen.getByTestId("admin-airhouse-removals-toggle"));
    expect(screen.queryByTestId("admin-airhouse-removal-error")).toBeNull();
  });

  it("says how many are shown when the list is cut", async () => {
    render(
      <DeletionBacklog fleet={fleet({ removals: { rows: [removal()], total: 450 } })} now={NOW} />
    );
    await userEvent.click(screen.getByTestId("admin-airhouse-removals-toggle"));
    expect(screen.getByTestId("admin-airhouse-removals-partial").textContent).toBe(
      "The oldest 1 of 450 are shown."
    );
  });
});

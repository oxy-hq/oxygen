import { describe, expect, it } from "vitest";
import type { PendingRemoval, RemovalBacklog } from "@/services/api/airhouseAdmin";
import {
  backlogLabel,
  backlogNeedsAttention,
  removalState,
  summarizeBacklog,
  waitingLabel,
  waitingSecs
} from "./removalsModel";

// The clock is an argument everywhere, so nothing here reads the real one.
const NOW = new Date("2026-12-20T12:00:00Z");

const removal = (over: Partial<PendingRemoval> = {}): PendingRemoval => ({
  tenant_id: "oxy-ws-gone",
  workspace_id: "w-1",
  has_service_account: true,
  waiting_since: "2026-12-20T11:00:00Z",
  attempts: 0,
  next_attempt_at: "2026-12-20T11:00:00Z",
  last_error: null,
  ...over
});

const backlog = (rows: PendingRemoval[], total = rows.length): RemovalBacklog => ({ rows, total });

describe("removalState", () => {
  it("is failing only once a try has said why", () => {
    expect(removalState(removal())).toBe("waiting");
    expect(removalState(removal({ attempts: 1 }))).toBe("waiting");
    expect(removalState(removal({ attempts: 3, last_error: "Airhouse answered 502" }))).toBe(
      "failing"
    );
  });

  it("treats an empty error as no error", () => {
    expect(removalState(removal({ last_error: "" }))).toBe("waiting");
  });
});

describe("waiting time", () => {
  it("counts from when the workspace was deleted", () => {
    expect(waitingSecs(removal(), NOW)).toBe(3600);
    expect(waitingLabel(removal(), NOW)).toBe("1 h");
    expect(waitingLabel(removal({ waiting_since: "2026-12-17T12:00:00Z" }), NOW)).toBe("3 d");
    expect(waitingLabel(removal({ waiting_since: "2026-12-20T11:58:00Z" }), NOW)).toBe("2 min");
  });

  it("never reads negative when the server's clock is ahead", () => {
    expect(waitingSecs(removal({ waiting_since: "2026-12-20T12:05:00Z" }), NOW)).toBe(0);
  });

  it("says unknown for a time it cannot read, not zero", () => {
    expect(waitingSecs(removal({ waiting_since: "garbage" }), NOW)).toBeNull();
    expect(waitingLabel(removal({ waiting_since: "garbage" }), NOW)).toBe("unknown");
  });
});

describe("summarizeBacklog", () => {
  it("counts failing rows and finds the oldest wait", () => {
    const summary = summarizeBacklog(
      backlog([
        removal({ tenant_id: "a", waiting_since: "2026-12-20T11:30:00Z" }),
        removal({ tenant_id: "b", waiting_since: "2026-12-18T12:00:00Z", last_error: "boom" }),
        removal({ tenant_id: "c", waiting_since: "2026-12-19T12:00:00Z", last_error: "boom" })
      ]),
      NOW
    );
    expect(summary).toEqual({ total: 3, failing: 2, oldestSecs: 172_800, partial: false });
  });

  it("is partial when more wait than were sent", () => {
    expect(summarizeBacklog(backlog([removal()], 450), NOW).partial).toBe(true);
  });

  it("skips an unreadable time when finding the oldest", () => {
    const summary = summarizeBacklog(
      backlog([removal({ waiting_since: "garbage" }), removal({ tenant_id: "b" })]),
      NOW
    );
    expect(summary.oldestSecs).toBe(3600);
    const none = summarizeBacklog(backlog([removal({ waiting_since: "garbage" })]), NOW);
    expect(none.oldestSecs).toBeNull();
  });
});

describe("backlogLabel", () => {
  it("is null when nothing waits", () => {
    expect(backlogLabel(summarizeBacklog(backlog([]), NOW))).toBeNull();
  });

  it("names the count, the failures and the oldest", () => {
    const rows = [
      removal({ waiting_since: "2026-12-17T12:00:00Z", last_error: "boom" }),
      removal({ tenant_id: "b" })
    ];
    expect(backlogLabel(summarizeBacklog(backlog(rows), NOW))).toBe(
      "2 waiting to be deleted · 1 failing · oldest 3 d"
    );
  });

  it("leaves out failing when none failed", () => {
    expect(backlogLabel(summarizeBacklog(backlog([removal()]), NOW))).toBe(
      "1 waiting to be deleted · oldest 1 h"
    );
  });

  it("reports the total even when only some rows were sent", () => {
    expect(backlogLabel(summarizeBacklog(backlog([removal()], 450), NOW))).toContain("450 waiting");
  });
});

describe("backlogNeedsAttention", () => {
  it("is true for a failing removal and false for a queue that is only waiting", () => {
    expect(backlogNeedsAttention(summarizeBacklog(backlog([removal()]), NOW))).toBe(false);
    expect(
      backlogNeedsAttention(summarizeBacklog(backlog([removal({ last_error: "x" })]), NOW))
    ).toBe(true);
  });
});

// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CustomAppsService, type VisitorRow } from "@/services/api/customApps";
import { ActivityVisitors } from "./ActivityVisitors";

vi.mock("@/services/api/customApps", () => ({
  CustomAppsService: { activityVisitors: vi.fn() }
}));

const row = (over: Partial<VisitorRow>): VisitorRow => ({
  user_id: "6f1c2a9e-0000-4000-8000-000000000001",
  user_email: "tay@oxy.tech",
  sessions: 1,
  views: 1,
  first_seen_at: new Date().toISOString(),
  last_seen_at: new Date().toISOString(),
  app_role: null,
  org_role: null,
  ...over
});

const renderTable = (rows: VisitorRow[]) => {
  vi.mocked(CustomAppsService.activityVisitors).mockResolvedValue(rows);
  render(
    <QueryClientProvider client={new QueryClient()}>
      <ActivityVisitors appId='app-1' />
    </QueryClientProvider>
  );
};

describe("ActivityVisitors", () => {
  afterEach(() => {
    cleanup();
    vi.resetAllMocks();
  });

  // A frontline (PIN) worker enrolled without a mailbox is stored with an empty
  // email, which rendered as a blank cell: a row of numbers with nobody on it.
  it("labels a visitor with no email instead of leaving the cell blank", async () => {
    renderTable([row({ user_email: "", sessions: 990 })]);

    const label = await screen.findByTestId("admin-app-activity-visitor-no-email");
    expect(label.textContent).toContain("No email");
    expect(label.textContent).toContain("6f1c2a9e");
    expect(label.getAttribute("title")).toContain("6f1c2a9e-0000-4000-8000-000000000001");
  });

  it("shows the email when there is one", async () => {
    renderTable([row({})]);

    expect(await screen.findByText("tay@oxy.tech")).toBeTruthy();
    expect(screen.queryByTestId("admin-app-activity-visitor-no-email")).toBeNull();
  });
});

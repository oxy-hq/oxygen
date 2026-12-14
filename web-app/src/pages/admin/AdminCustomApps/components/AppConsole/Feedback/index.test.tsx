// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CustomAppsService, type EventOccurrenceRow } from "@/services/api/customApps";
import type { CustomApp } from "@/types/apps";

vi.mock("@/services/api/customApps", () => ({
  CustomAppsService: { activityEventOccurrences: vi.fn() }
}));

import { FeedbackPage } from "./index";

const app = { id: "app-1", name: "Ops", org_slug: "acme", slug: "ops" } as CustomApp;

let n = 0;
const answer = (
  survey: string,
  answers: Record<string, unknown>,
  over: Record<string, unknown> = {}
): EventOccurrenceRow => {
  n += 1;
  return {
    id: `e-${n}`,
    event_name: "oxy-survey",
    user_email: "ana@acme.test",
    occurred_at: `2026-11-30T10:0${n % 10}:00Z`,
    payload: { survey, answers, dismissed: false, path: "/checklists", recordingId: "", ...over }
  };
};

const renderPage = () =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <MemoryRouter initialEntries={["/admin/apps/acme/ops/feedback?env=staging"]}>
        <FeedbackPage app={app} />
      </MemoryRouter>
    </QueryClientProvider>
  );

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("Feedback page", () => {
  it("reads survey answers through the activity route, 90 days, up to 1000", async () => {
    vi.mocked(CustomAppsService.activityEventOccurrences).mockResolvedValue([]);
    renderPage();
    await screen.findByTestId("admin-app-feedback-empty");
    expect(CustomAppsService.activityEventOccurrences).toHaveBeenCalledWith(
      "app-1",
      "oxy-survey",
      90,
      1000
    );
  });

  it("sums each survey's questions by type, and links a typed answer to its session", async () => {
    vi.mocked(CustomAppsService.activityEventOccurrences).mockResolvedValue([
      answer("checklist-ease", { nps: 10, why: "slow photos" }, { recordingId: "r-5" }),
      answer("checklist-ease", { nps: 3 }),
      answer("checklist-ease", {}, { dismissed: true })
    ]);
    renderPage();
    const counts = await screen.findByTestId("admin-app-feedback-checklist-ease-counts");
    expect(counts.textContent).toBe("2 responses · 33% dismissed");
    expect(screen.getByTestId("admin-app-feedback-question-nps-score").textContent).toBe("0");
    const text = screen.getByTestId("admin-app-feedback-text");
    expect(within(text).getByText("slow photos")).toBeInTheDocument();
    expect(within(text).getByTestId("admin-app-feedback-session").getAttribute("href")).toBe(
      "/admin/apps/acme/ops/sessions?env=staging&recording=r-5"
    );
  });

  it("shows how to declare a survey when there are no answers", async () => {
    vi.mocked(CustomAppsService.activityEventOccurrences).mockResolvedValue([]);
    renderPage();
    const empty = await screen.findByTestId("admin-app-feedback-empty");
    expect(within(empty).getByTestId("admin-app-feedback-example").textContent).toContain(
      '"id": "checklist-ease"'
    );
    expect(empty.textContent).toContain('window.oxySurvey.show("checklist-ease")');
  });
});

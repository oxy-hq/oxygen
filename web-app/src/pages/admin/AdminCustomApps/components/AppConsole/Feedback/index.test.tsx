// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, within } from "@testing-library/react";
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

/** The page with the console's environment strip on `environment` (`?env=`). */
const renderPage = (environment = "staging", forApp: CustomApp = app) =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <MemoryRouter
        initialEntries={[
          `/admin/apps/acme/ops/feedback${environment === "production" ? "" : `?env=${environment}`}`
        ]}
      >
        <FeedbackPage app={forApp} environment={environment} />
      </MemoryRouter>
    </QueryClientProvider>
  );

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  vi.unstubAllGlobals();
});

/** The app with its public URL, which the page reads the survey definitions from. */
const served = { ...app, url: "https://oxy.test/customer-apps/acme/ops/" } as CustomApp;

/** `oxy-app.json` declaring `checklist-ease` with one stars question, `ease`. */
const manifest = {
  schemaVersion: 2,
  slug: "ops",
  insights: {
    surveys: [
      {
        id: "checklist-ease",
        questions: [{ id: "ease", type: "stars", prompt: "How easy was this?" }]
      }
    ]
  }
};

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" }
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

  it("sums each survey's questions by type, and links a typed answer to its production session", async () => {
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
    // Answers are production's whatever the strip says, so their sessions open there:
    // under Staging, a production recording id answered "This recording is not here".
    expect(within(text).getByTestId("admin-app-feedback-session").getAttribute("href")).toBe(
      "/admin/apps/acme/ops/sessions?recording=r-5"
    );
  });

  it("says its answers are production's when another environment is picked", async () => {
    vi.mocked(CustomAppsService.activityEventOccurrences).mockResolvedValue([
      answer("checklist-ease", { nps: 9 })
    ]);
    renderPage("staging");
    await screen.findByTestId("admin-app-feedback-checklist-ease-counts");
    expect(screen.getByTestId("admin-app-feedback-production-only").textContent).toContain(
      "kept for production only"
    );
    expect(screen.getByTestId("apps-console-panel-survey-checklist-ease-scope").textContent).toBe(
      "Production"
    );
    // Positive control: on production itself there is nothing to warn about.
    cleanup();
    renderPage("production");
    await screen.findByTestId("admin-app-feedback-checklist-ease-counts");
    expect(screen.queryByTestId("admin-app-feedback-production-only")).toBeNull();
    expect(screen.getByTestId("apps-console-panel-survey-checklist-ease-scope").textContent).toBe(
      "Production"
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

describe("Feedback page, with the app's survey definitions", () => {
  it("sums a question as oxy-app.json types it: one star is a star, not a thumbs up", async () => {
    const fetchMock = vi.fn().mockResolvedValue(json(manifest));
    vi.stubGlobal("fetch", fetchMock);
    vi.mocked(CustomAppsService.activityEventOccurrences).mockResolvedValue([
      answer("checklist-ease", { ease: 1 })
    ]);
    renderPage("production", served);
    const question = await screen.findByTestId("admin-app-feedback-question-ease");
    expect(question.dataset).toMatchObject({ kind: "stars", kindSource: "definition" });
    expect(screen.getByTestId("admin-app-feedback-question-ease-score").textContent).toBe("1.0");
    expect(question.textContent).not.toContain("thumbs up");
    const [url, init] = fetchMock.mock.calls[0];
    expect(String(url)).toBe("https://oxy.test/customer-apps/acme/ops/oxy-app.json");
    expect(init).toMatchObject({ credentials: "include" });
  });

  it("shows nothing summed until the definitions are in, so a type never changes under the reader", async () => {
    let answerFile: (r: Response) => void = () => {};
    vi.stubGlobal(
      "fetch",
      vi.fn(() => new Promise<Response>((resolve) => (answerFile = resolve)))
    );
    vi.mocked(CustomAppsService.activityEventOccurrences).mockResolvedValue([
      answer("checklist-ease", { ease: 1 })
    ]);
    renderPage("production", served);
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    expect(CustomAppsService.activityEventOccurrences).toHaveBeenCalled();
    expect(screen.queryByTestId("admin-app-feedback-question-ease")).toBeNull();
    await act(async () => answerFile(json(manifest)));
    const question = await screen.findByTestId("admin-app-feedback-question-ease");
    expect(question.dataset.kind).toBe("stars");
  });

  it("reads the answers when the app's gate refuses the file, and does not guess thumbs from a 1", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("Forbidden", { status: 403 })));
    vi.mocked(CustomAppsService.activityEventOccurrences).mockResolvedValue([
      answer("checklist-ease", { ease: 1 })
    ]);
    renderPage("production", served);
    const question = await screen.findByTestId("admin-app-feedback-question-ease");
    expect(question.dataset).toMatchObject({ kind: "values", kindSource: "answers" });
    // Refused is not removed: the page does not know what the app declares.
    expect(screen.getByTestId("admin-app-feedback-question-ease-unknown").textContent).toContain(
      "could not be read"
    );
    expect(question.textContent).not.toContain("Not in this app");
    expect(question.textContent).not.toContain("thumbs up");
  });

  it("says a declared question is declared when none of its answers fit its type now", async () => {
    // `ease` is stars now; its only answers, 0, were given when it was NPS.
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(json(manifest)));
    vi.mocked(CustomAppsService.activityEventOccurrences).mockResolvedValue([
      answer("checklist-ease", { ease: 0 }),
      answer("checklist-ease", { ease: 0 })
    ]);
    renderPage("production", served);
    const question = await screen.findByTestId("admin-app-feedback-question-ease");
    expect(question.dataset).toMatchObject({ kind: "values", kindSource: "answers" });
    const note = screen.getByTestId("admin-app-feedback-question-ease-unknown").textContent;
    expect(note).toContain("fit the type this app’s surveys give it now");
    expect(note).not.toContain("Not in this app");
  });

  it("says a question the app's file no longer names is not in its surveys", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(json(manifest)));
    vi.mocked(CustomAppsService.activityEventOccurrences).mockResolvedValue([
      answer("removed-survey", { rate: 1 })
    ]);
    renderPage("production", served);
    await screen.findByTestId("admin-app-feedback-question-rate");
    expect(screen.getByTestId("admin-app-feedback-question-rate-unknown").textContent).toContain(
      "Not in this app’s surveys now"
    );
  });

  it("reads the answers when the app host answers its HTML shell for the file", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        new Response("<!doctype html><title>Ops</title>", {
          status: 200,
          headers: { "content-type": "text/html" }
        })
      )
    );
    vi.mocked(CustomAppsService.activityEventOccurrences).mockResolvedValue([
      answer("checklist-ease", { ease: 9 })
    ]);
    renderPage("production", served);
    const question = await screen.findByTestId("admin-app-feedback-question-ease");
    expect(question.dataset).toMatchObject({ kind: "nps", kindSource: "answers" });
  });
});

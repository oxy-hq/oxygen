// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { AxiosError, type AxiosResponse } from "axios";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AppInsightsAiService, type InsightNote } from "@/services/api/appInsightsAi";
import type { CustomApp } from "@/types/apps";

vi.mock("@/services/api/appInsightsAi", () => ({
  AppInsightsAiService: { ask: vi.fn(), notes: vi.fn() }
}));

import { AskPanel } from "./AskPanel";

const app = { id: "app-1", name: "Ops", org_slug: "acme", slug: "ops" } as CustomApp;

const Q1 = "Where do people give up?";
const Q2 = "Where is it slow?";

const answer = (body: Record<string, unknown>): InsightNote => ({
  kind: "ask",
  key: "q-1",
  createdAt: "2026-12-16T12:00:00Z",
  model: "gpt-4.1",
  status: "done",
  body: { answer: "On /photos, after the upload.", sessions: ["r-3"], ...body }
});

const badGateway = () =>
  new AxiosError("Request failed with status code 502", "ERR_BAD_RESPONSE", undefined, undefined, {
    status: 502,
    data: { error: "insights query failed" }
  } as AxiosResponse);

const renderPanel = () =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <MemoryRouter>
        <AskPanel app={app} environment='production' scope={{ label: "Production" }} />
      </MemoryRouter>
    </QueryClientProvider>
  );

const ask = (question: string) => {
  fireEvent.change(screen.getByTestId("admin-app-insights-question"), {
    target: { value: question }
  });
  fireEvent.click(screen.getByTestId("admin-app-insights-ask-submit"));
};

/** The question shown above the answer: the box it was typed in holds it too. */
const shownQuestion = (question: string) => screen.queryByText(question, { ignore: "textarea" });

afterEach(() => {
  cleanup();
  // Reset, not clear: a case that stops early leaves its queued answers behind.
  vi.resetAllMocks();
});

describe("Ask panel", () => {
  it("keeps an answer under the question it answers when the next question fails to send", async () => {
    vi.mocked(AppInsightsAiService.ask)
      .mockResolvedValueOnce({ queued: true, kind: "ask", key: "q-1" })
      .mockRejectedValueOnce(badGateway());
    vi.mocked(AppInsightsAiService.notes).mockImplementation(async (_o, _a, q) =>
      q.key === "q-1" ? [answer({})] : []
    );
    renderPanel();
    ask(Q1);
    const shown = await screen.findByTestId("admin-app-insights-answer");
    expect(shownQuestion(Q1)).toBeInTheDocument();

    ask(Q2);
    await waitFor(() => expect(AppInsightsAiService.ask).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.getByTestId("admin-app-insights-ask-submit")).toBeEnabled());
    // The answer on screen is still the first one, under its own question, not under Q2.
    expect(screen.getByTestId("admin-app-insights-answer")).toBe(shown);
    expect(shownQuestion(Q2)).toBeNull();
    expect(shownQuestion(Q1)).toBeInTheDocument();
    const failed = await screen.findByTestId("admin-app-insights-ask-failed");
    expect(failed.textContent).toContain(Q2);
    expect(failed.textContent).toContain("insights query failed");
  });

  it("clears the failure once a question is asked again", async () => {
    vi.mocked(AppInsightsAiService.ask)
      .mockRejectedValueOnce(badGateway())
      .mockResolvedValueOnce({ queued: true, kind: "ask", key: "q-1" });
    vi.mocked(AppInsightsAiService.notes).mockImplementation(async (_o, _a, q) =>
      q.key === "q-1" ? [answer({})] : []
    );
    renderPanel();
    ask(Q1);
    await screen.findByTestId("admin-app-insights-ask-failed");
    expect(shownQuestion(Q1)).toBeNull();
    ask(Q1);
    await screen.findByTestId("admin-app-insights-answer");
    await waitFor(() => expect(screen.queryByTestId("admin-app-insights-ask-failed")).toBeNull());
    expect(shownQuestion(Q1)).toBeInTheDocument();
  });

  it("says what the answer was drawn from", async () => {
    vi.mocked(AppInsightsAiService.ask).mockResolvedValue({
      queued: true,
      kind: "ask",
      key: "q-1"
    });
    vi.mocked(AppInsightsAiService.notes).mockResolvedValue([
      answer({ coverage: { sessionsRead: 12, capped: false, oldestMs: 0, errorsHours: 168 } })
    ]);
    renderPanel();
    ask(Q1);
    const shown = await screen.findByTestId("admin-app-insights-answer");
    expect(within(shown).getByTestId("admin-app-insight-coverage").textContent).toBe(
      "Read all 12 sessions of the window. Browser errors: the last 7 days."
    );
  });
});

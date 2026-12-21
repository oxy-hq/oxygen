// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AppInsightsAiService, type InsightNote } from "@/services/api/appInsightsAi";
import type { CustomApp } from "@/types/apps";

vi.mock("@/services/api/appInsightsAi", () => ({
  AppInsightsAiService: { ask: vi.fn(), notes: vi.fn() }
}));

import { DigestPanel } from "./DigestPanel";

const app = { id: "app-1", name: "Ops", org_slug: "acme", slug: "ops" } as CustomApp;

const digest = (key: string, createdAt: string, headline: string, body = {}): InsightNote => ({
  kind: "digest",
  key,
  createdAt,
  model: "gpt-4.1",
  status: "done",
  body: { headline, findings: [], ...body }
});

// The sweep writes a 24-hour digest every six hours, so within three days the newest ten
// are all 24-hour ones, and a 30-day digest asked for before them is not among them.
const day = 86_400;
const stored: InsightNote[] = [
  ...Array.from({ length: 11 }, (_, i) =>
    digest(
      `${1_797_400_800 + (11 - i) * 21_600}-24h`,
      `2026-12-${String(16 - Math.floor(i / 4)).padStart(2, "0")}T${String(20 - (i % 4) * 6).padStart(2, "0")}:00:00Z`,
      `Day digest ${11 - i}`
    )
  ),
  digest(`${1_797_400_800 - 30 * day}-720h`, "2026-12-13T09:00:00Z", "A smooth month.")
];

/** The notes route: the newest ten of a kind, narrowed to one window's length when asked. */
const route = async (
  _o: string,
  _a: string,
  q: { kind: string; key?: string; hours?: number }
): Promise<InsightNote[]> =>
  q.kind !== "digest" || q.key
    ? []
    : stored.filter((n) => !q.hours || n.key.endsWith(`-${q.hours}h`)).slice(0, 10);

const renderPanel = () =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <MemoryRouter>
        <DigestPanel app={app} environment='production' scope={{ label: "Production" }} />
      </MemoryRouter>
    </QueryClientProvider>
  );

const pickWindow = (label: string) =>
  fireEvent.click(within(screen.getByTestId("admin-app-insights-window")).getByText(label));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("Digest panel", () => {
  it("shows the digest of the window picked, and says which window it is", async () => {
    vi.mocked(AppInsightsAiService.notes).mockImplementation(route);
    renderPanel();
    const headline = await screen.findByTestId("admin-app-insights-digest-headline");
    expect(headline.textContent).toBe("Day digest 11");
    expect(screen.getByTestId("admin-app-insight-meta").textContent).toContain(
      "Over the last 24 hours"
    );

    pickWindow("30d");
    await waitFor(() =>
      expect(screen.getByTestId("admin-app-insights-digest-headline").textContent).toBe(
        "A smooth month."
      )
    );
    expect(screen.getByTestId("admin-app-insight-meta").textContent).toContain(
      "Over the last 30 days"
    );
    expect(AppInsightsAiService.notes).toHaveBeenLastCalledWith("acme", "ops", {
      kind: "digest",
      key: undefined,
      environment: "production",
      hours: 720
    });
  });

  it("never shows a digest of another window under the picker, even from a server that sends one", async () => {
    // A server older than the window filter answers every read with the newest ten.
    vi.mocked(AppInsightsAiService.notes).mockImplementation(async (o, a, q) =>
      route(o, a, { ...q, hours: undefined })
    );
    renderPanel();
    expect((await screen.findByTestId("admin-app-insights-digest-headline")).textContent).toBe(
      "Day digest 11"
    );
    pickWindow("7d");
    expect(await screen.findByTestId("admin-app-insights-digest-none")).toBeInTheDocument();
    expect(screen.queryByTestId("admin-app-insights-digest-headline")).toBeNull();
  });

  it("says why it cannot write a digest while one of another window is being written", async () => {
    vi.mocked(AppInsightsAiService.notes).mockResolvedValue([]);
    vi.mocked(AppInsightsAiService.ask).mockResolvedValue({
      key: "1797400800-24h",
      queued: true
    } as never);
    renderPanel();
    await screen.findByTestId("admin-app-insights-digest-none");
    fireEvent.click(screen.getByTestId("admin-app-insights-digest-ask"));
    await screen.findByTestId("admin-app-insight-writing");

    pickWindow("7d");
    expect(await screen.findByTestId("admin-app-insights-digest-elsewhere")).toHaveTextContent(
      "A digest of the last 24 hours is being written; pick 24h to see it."
    );
    expect(screen.getByTestId("admin-app-insights-digest-ask")).toBeDisabled();
    pickWindow("24h");
    expect(await screen.findByTestId("admin-app-insight-writing")).toBeInTheDocument();
    expect(screen.queryByTestId("admin-app-insights-digest-elsewhere")).toBeNull();
  });

  it("says what the digest read: only the newest sessions, back to when", async () => {
    vi.mocked(AppInsightsAiService.notes).mockResolvedValue([
      digest("1797400800-720h", "2026-12-16T09:00:00Z", "A busy month.", {
        coverage: {
          sessionsRead: 200,
          capped: true,
          oldestMs: Date.UTC(2026, 10, 30),
          errorsHours: 168
        }
      })
    ]);
    renderPanel();
    pickWindow("30d");
    const coverage = await screen.findByTestId("admin-app-insight-coverage");
    expect(coverage.textContent).toContain("Read the newest 200 sessions only");
    expect(coverage.textContent).toContain("Browser errors: the last 7 days.");
  });
});

// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AppReplaysService, type LiveViewer } from "@/services/api/appReplays";
import type { CustomApp } from "@/types/apps";

vi.mock("@/services/api/appReplays", () => ({ AppReplaysService: { get: vi.fn() } }));
vi.mock("rrweb", async () => await import("../__tests__/fakeRrweb"));

import { Replayer, recording, summary } from "../__tests__/fakeRrweb";
import { LivePlayer } from "./LivePlayer";

const app = { id: "app-1", name: "Ops", org_slug: "acme", slug: "ops" } as CustomApp;
const get = vi.mocked(AppReplaysService.get);

const viewer = {
  recordingId: "rec-1",
  userId: "u-1",
  userEmail: "ana@acme.test",
  startedAt: "2026-12-16T04:45:00Z",
  lastSeenAt: "2026-12-16T04:45:50Z",
  currentPath: "/checklists",
  viewportWidth: 390
};

afterEach(() => {
  vi.useRealTimers();
  cleanup();
  vi.clearAllMocks();
  Replayer.instances.length = 0;
});

const httpError = (status: number) =>
  Object.assign(new Error(`HTTP ${status}`), { isAxiosError: true, response: { status } });

const renderPlayer = (who: Partial<LiveViewer> = {}) =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <MemoryRouter>
        <LivePlayer
          app={app}
          environment='production'
          scope={{ label: "Production" }}
          viewer={{ ...viewer, ...who }}
          onClose={() => {}}
        />
      </MemoryRouter>
    </QueryClientProvider>
  );

describe("LivePlayer: who and when", () => {
  it("names a PIN worker by their account name, as the session list does", async () => {
    get.mockResolvedValue(recording(summary()));
    renderPlayer({ userEmail: "", userId: "8c1f2a3b-0000", userName: "Jadee Magana" });
    expect(await screen.findByText("Jadee Magana")).toBeInTheDocument();
    expect(screen.queryByText(/No email/)).toBeNull();
  });

  it("once they have gone quiet, a recording past the live read's reach is not an error", async () => {
    const first = recording(summary());
    get
      .mockResolvedValueOnce(first)
      .mockImplementation(async () => ({ ...first, events: [], lastSeq: 3 }));
    vi.useFakeTimers({ shouldAdvanceTime: true });
    renderPlayer();
    await waitFor(() => expect(Replayer.instances.at(-1)?.startLive).toHaveBeenCalled());
    await act(() => vi.advanceTimersByTimeAsync(95_000));
    expect(screen.getByTestId("admin-app-live-status")).toHaveTextContent("they may have left");

    // Three hours on, the live read no longer reaches the recording: a 404.
    get.mockRejectedValue(httpError(404));
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(screen.queryByTestId("admin-app-live-error")).toBeNull();

    // A real failure still says so, with the wait it really has.
    get.mockRejectedValue(httpError(502));
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(await screen.findByTestId("admin-app-live-error")).toHaveTextContent(
      "Could not read their session. It is tried again in 30 seconds."
    );
  });
});

describe("LivePlayer", () => {
  it("keeps asking once the person goes quiet, and plays on when they come back", async () => {
    const first = recording(summary());
    const quiet = { ...first, events: [] as typeof first.events, lastSeq: 3 };
    const back = {
      ...first,
      events: [{ type: 3, timestamp: 600_000, data: {} }] as typeof first.events,
      lastSeq: 4
    };
    // Each read answers a new object, as the network does.
    get.mockResolvedValueOnce(first).mockImplementation(async () => ({ ...quiet, events: [] }));
    // Fake timers that still move with real time, so the polls can be skipped.
    vi.useFakeTimers({ shouldAdvanceTime: true });
    render(
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <MemoryRouter>
          <LivePlayer
            app={app}
            environment='production'
            scope={{ label: "Production" }}
            viewer={viewer}
            onClose={() => {}}
          />
        </MemoryRouter>
      </QueryClientProvider>
    );
    const player = await waitFor(() => {
      const made = Replayer.instances.at(-1);
      expect(made?.startLive).toHaveBeenCalled();
      return made as Replayer;
    });
    const status = screen.getByTestId("admin-app-live-status");

    // A minute and a half with nothing new: they may have left, and are still asked
    // after, every thirty seconds rather than every five.
    await act(() => vi.advanceTimersByTimeAsync(95_000));
    const reads = get.mock.calls.length;
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(get.mock.calls.length).toBe(reads + 1);
    expect(status).toHaveTextContent("they may have left");

    // They are back: the view is live again and plays what they did.
    get.mockImplementationOnce(async () => back);
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    await waitFor(() => expect(status).toHaveTextContent("Live, about 20 seconds behind"));
    expect(player.addEvent).toHaveBeenLastCalledWith(back.events[0]);
  });
});

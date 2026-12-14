import { vi } from "vitest";
import type { ReplayRecording, ReplaySummary } from "@/services/api/appReplays";

/**
 * A stand-in for rrweb's `Replayer`, for `vi.mock("rrweb", …)`. jsdom has no sandboxed
 * iframe, so the real one refuses to rebuild a page in it. This one has rrweb's shape
 * and checks what the console owns: that a player is mounted into the stage, driven,
 * fed, and taken down again.
 */
export class Replayer {
  static instances: Replayer[] = [];
  root: HTMLElement;
  config: Record<string, unknown>;
  wrapper = document.createElement("div");
  iframe = document.createElement("iframe");
  listeners = new Map<string, unknown>();
  destroyed = false;
  service = { state: { matches: () => false } };
  play = vi.fn();
  pause = vi.fn();
  setConfig = vi.fn();
  startLive = vi.fn();
  addEvent = vi.fn();
  getCurrentTime = () => 0;
  constructor(_events: unknown[], config: { root: HTMLElement } & Record<string, unknown>) {
    this.root = config.root;
    this.config = config;
    this.wrapper.appendChild(this.iframe);
    this.root.appendChild(this.wrapper);
    Replayer.instances.push(this);
  }
  on(name: string, handler: unknown) {
    this.listeners.set(name, handler);
  }
  off(name: string) {
    this.listeners.delete(name);
  }
  destroy() {
    this.destroyed = true;
    this.root.removeChild(this.wrapper);
  }
}

export const ReplayerEvents = {
  Resize: "resize",
  Start: "start",
  Pause: "pause",
  Finish: "finish",
  SkipStart: "skip-start",
  SkipEnd: "skip-end"
};

export const summary = (over: Partial<ReplaySummary> = {}): ReplaySummary => ({
  recordingId: "rec-1",
  sessionId: "s-1",
  userId: "7b0c3f8e-0000-4000-8000-000000000001",
  userEmail: "ana@acme.test",
  environment: "production",
  buildId: "b-1",
  startedAt: "2026-11-30T10:00:00Z",
  endedAt: "2026-11-30T10:04:12Z",
  durationMs: 252_000,
  chunks: 3,
  bytes: 1000,
  events: 40,
  clicks: 9,
  rageClicks: 0,
  errors: 0,
  networkErrors: 0,
  navigations: 2,
  deadClicks: 0,
  score: 0,
  reason: "",
  paths: ["/checklists", "/temperature"],
  userAgent: "Mozilla/5.0",
  viewportWidth: 1024,
  ...over
});

/** A page load, the page, an error 2 s in and a route change 4 s in. */
export const recording = (replay: ReplaySummary): ReplayRecording => ({
  replay,
  missingChunks: 1,
  truncated: false,
  lastSeq: 3,
  events: [
    {
      type: 4,
      timestamp: 1000,
      data: { href: "https://h/customer-apps/acme/ops/checklists", width: 1024, height: 768 }
    },
    {
      type: 2,
      timestamp: 1001,
      data: {
        node: {
          type: 0,
          id: 1,
          childNodes: [
            {
              type: 2,
              id: 2,
              tagName: "html",
              attributes: {},
              childNodes: [{ type: 2, id: 3, tagName: "body", attributes: {}, childNodes: [] }]
            }
          ]
        },
        initialOffset: { top: 0, left: 0 }
      }
    },
    {
      type: 5,
      timestamp: 3000,
      data: { tag: "oxy-error", payload: { name: "TypeError", message: "x is undefined" } }
    },
    { type: 5, timestamp: 5000, data: { tag: "oxy-nav", payload: { path: "/temperature" } } }
  ] as unknown as ReplayRecording["events"]
});

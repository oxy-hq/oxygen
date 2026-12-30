// `slackSource` against a mocked `ctx.fetch` that answers like Slack's Web API.

import { afterEach, describe, expect, it, vi } from "vitest";
import { definePipelineSource, utf8Length } from "../custom-app/pipeline-source";
import { createTestContext } from "../testing/context";
import { slackSource, slackTs } from "./slack";

const manifest = {
  schemaVersion: 2,
  slug: "slack-pull",
  functions: { pull: { pipelineSource: true, timeoutSeconds: 300 } }
};

function paramsOf(url: string): Record<string, string> {
  return Object.fromEntries(
    (url.split("?")[1] ?? "")
      .split("&")
      .filter(Boolean)
      .map((p) => p.split("=").map(decodeURIComponent) as [string, string])
  );
}

function setup(config: Parameters<typeof slackSource>[0] = {}) {
  const t = createTestContext(manifest, { function: "pull", env: { SLACK_BOT_TOKEN: "xoxb-1" } });
  const handler = definePipelineSource({ timeoutSeconds: 300, ...slackSource(config) });
  return { t, handler };
}

/** conversations.history: two pages for C1, one for C2, newest first, honouring `oldest`. */
function historyApi(url: string) {
  const { channel, cursor, oldest } = paramsOf(url);
  const pages: Record<string, { ts: string; text: string }[][]> = {
    C1: [
      [
        { ts: "1700000004.000000", text: "d" },
        { ts: "1700000003.000000", text: "c" }
      ],
      [{ ts: "1700000002.000000", text: "b" }]
    ],
    C2: [[{ ts: "1700000001.000000", text: "a" }]]
  };
  const at = cursor ? Number(cursor.slice(1)) : 0;
  const all = pages[channel] ?? [];
  const messages = (all[at] ?? []).filter((m) => !oldest || Number(m.ts) > Number(oldest));
  const next = at + 1 < all.length ? `p${at + 1}` : "";
  return { body: JSON.stringify({ ok: true, messages, response_metadata: { next_cursor: next } }) };
}

afterEach(() => vi.useRealTimers());

describe("slackSource", () => {
  it("messages: reads every channel's pages, tags each message with its channel, and stores this run's clock", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(Date.UTC(2026, 11, 29, 12, 0, 0));
    const { t, handler } = setup({ channels: ["C1", "C2"], resources: ["messages"] });
    t.state.fetch.on(/conversations\.history/, historyApi);
    const run = await t.runPipelineSource(handler, { resource: "messages" });
    expect(run.failure).toBeUndefined();
    expect(run.records.map((r) => [r.channel, r.text])).toEqual([
      ["C1", "d"],
      ["C1", "c"],
      ["C1", "b"],
      ["C2", "a"]
    ]);
    // The next run starts a minute before this one began.
    expect(run.cursor).toEqual({ since: slackTs(Date.UTC(2026, 11, 29, 11, 59, 0)), covered: 2 });
    expect(t.state.fetch.received.map((r) => paramsOf(r.url))).toEqual([
      { channel: "C1", limit: "200" },
      { channel: "C1", limit: "200", cursor: "p1" },
      { channel: "C2", limit: "200" }
    ]);
    expect((t.state.fetch.received[0].init.headers as Record<string, string>).Authorization).toBe(
      "Bearer xoxb-1"
    );
  });

  it("messages: resumes with oldest from the stored cursor", async () => {
    const { t, handler } = setup({ channels: ["C1", "C2"], resources: ["messages"] });
    t.state.fetch.on(/conversations\.history/, historyApi);
    const run = await t.runPipelineSource(handler, {
      resource: "messages",
      cursor: { since: "1700000002.500000" }
    });
    expect(run.records.map((r) => r.text)).toEqual(["d", "c"]);
    expect(paramsOf(t.state.fetch.received[0].url).oldest).toBe("1700000002.500000");
  });

  it("messages: a channel appended since the last run is read from oldest, its whole history", async () => {
    const { t, handler } = setup({ channels: ["C1", "C2"], resources: ["messages"] });
    t.state.fetch.on(/conversations\.history/, historyApi);
    // The stored watermark covers only C1, the list as it was.
    const run = await t.runPipelineSource(handler, {
      resource: "messages",
      cursor: { since: "1700000002.500000", covered: 1 }
    });
    expect(run.records.map((r) => [r.channel, r.text])).toEqual([
      ["C1", "d"],
      ["C1", "c"],
      ["C2", "a"]
    ]);
    const c2 = t.state.fetch.received.find((r) => paramsOf(r.url).channel === "C2");
    expect(c2 && paramsOf(c2.url).oldest).toBeUndefined();
    expect(run.cursor).toMatchObject({ covered: 2 });
  });

  it("messages: a cursor between pages stays small (a channel index, a token, two timestamps)", async () => {
    const { t, handler } = setup({ channels: ["C1", "C2"], resources: ["messages"] });
    t.state.fetch.on(/conversations\.history/, historyApi);
    const run = await t.runPipelineSource(handler, {
      resource: "messages",
      limits: { recordsPerPage: 2 }
    });
    expect(run.pages.length).toBeGreaterThan(1);
    for (const page of run.pages) expect(utf8Length(JSON.stringify(page.cursor))).toBeLessThan(120);
  });

  it("channels: follows next_cursor with airway's types filter, full refresh", async () => {
    const { t, handler } = setup({ resources: ["channels"] });
    t.state.fetch.on(/conversations\.list/, (url) =>
      paramsOf(url).cursor === "n2"
        ? {
            body: JSON.stringify({
              ok: true,
              channels: [{ id: "C2" }],
              response_metadata: { next_cursor: "" }
            })
          }
        : {
            body: JSON.stringify({
              ok: true,
              channels: [{ id: "C1" }],
              response_metadata: { next_cursor: "n2" }
            })
          }
    );
    const run = await t.runPipelineSource(handler, { resource: "channels" });
    expect(run.records.map((r) => r.id)).toEqual(["C1", "C2"]);
    expect(run.cursor).toBeNull();
    expect(paramsOf(t.state.fetch.received[0].url).types).toBe("public_channel,private_channel");
  });

  it("retries ok:false ratelimited and refuses ok:false invalid_auth", async () => {
    const a = setup({ resources: ["users"] });
    a.t.state.fetch.on(/users\.list/, { body: '{"ok":false,"error":"ratelimited"}' });
    const limited = await a.t.runPipelineSource(a.handler, { resource: "users" });
    expect(limited.failure).toMatchObject({ code: "source_failed", retryable: true });

    const b = setup({ resources: ["users"] });
    b.t.state.fetch.on(/users\.list/, { body: '{"ok":false,"error":"invalid_auth"}' });
    const denied = await b.t.runPipelineSource(b.handler, { resource: "users" });
    expect(denied.failure).toMatchObject({ retryable: false });
    expect(denied.failure?.message).toContain("invalid_auth");
  });

  it("serves messages only with channels", () => {
    expect(Object.keys(slackSource().resources)).toEqual(["channels", "users"]);
    expect(Object.keys(slackSource({ channels: ["C1"] }).resources)).toEqual([
      "channels",
      "users",
      "messages"
    ]);
    expect(() => slackSource({ resources: ["messages"] })).toThrow(/needs `channels`/);
  });
});

// `githubSource` against a mocked `ctx.fetch` that pages like GitHub's REST API.

import { describe, expect, it } from "vitest";
import { definePipelineSource } from "../custom-app/pipeline-source";
import { createTestContext } from "../testing/context";
import { githubSource } from "./github";

const manifest = {
  schemaVersion: 2,
  slug: "gh-pull",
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

function setup(config: Partial<Parameters<typeof githubSource>[0]> = {}) {
  const t = createTestContext(manifest, { function: "pull", env: { GITHUB_TOKEN: "ghp_x" } });
  const handler = definePipelineSource({
    timeoutSeconds: 300,
    ...githubSource({ owner: "acme", repo: "web", ...config })
  });
  return { t, handler };
}

/** 250 issues, one a minute from 2026-03-01, oldest first by updated_at. */
const ISSUES = Array.from({ length: 250 }, (_, i) => ({
  id: i + 1,
  number: i + 1,
  updated_at: new Date(Date.UTC(2026, 2, 1) + i * 60_000).toISOString().replace(".000Z", "Z"),
  ...(i % 5 === 0 ? { pull_request: { url: "…" } } : {})
}));

/** GitHub's issues endpoint: `since` (at or after), sort=updated asc, page/per_page. */
function issuesApi(url: string) {
  const { since, page, per_page } = paramsOf(url);
  const n = Number(page);
  const size = Number(per_page);
  const after = ISSUES.filter((r) => !since || Date.parse(r.updated_at) >= Date.parse(since));
  return { body: JSON.stringify(after.slice((n - 1) * size, n * size)) };
}

describe("githubSource", () => {
  it("issues: pages through everything with sort=updated asc and stores the newest updated_at", async () => {
    const { t, handler } = setup({ resources: ["issues"] });
    t.state.fetch.on(/\/repos\/acme\/web\/issues\?/, issuesApi);
    const run = await t.runPipelineSource(handler, { resource: "issues" });
    expect(run.failure).toBeUndefined();
    expect(new Set(run.records.map((r) => r.id)).size).toBe(250);
    expect(run.cursor).toEqual({ since: ISSUES[249].updated_at });
    const first = t.state.fetch.received[0];
    expect(paramsOf(first.url)).toEqual({
      state: "all",
      sort: "updated",
      direction: "asc",
      page: "1",
      per_page: "100"
    });
    const headers = first.init.headers as Record<string, string>;
    expect(headers.Authorization).toBe("Bearer ghp_x");
    expect(headers.Accept).toBe("application/vnd.github+json");
    expect(headers["X-GitHub-Api-Version"]).toBe("2022-11-28");
  });

  it("issues: resumes from a stored cursor, asking a second before it", async () => {
    const { t, handler } = setup({ resources: ["issues"] });
    t.state.fetch.on(/\/issues\?/, issuesApi);
    const since = ISSUES[239].updated_at;
    const run = await t.runPipelineSource(handler, { resource: "issues", cursor: { since } });
    expect(paramsOf(t.state.fetch.received[0].url).since).toBe(
      new Date(Date.parse(since) - 1000).toISOString().replace(".000Z", "Z")
    );
    expect(run.records.map((r) => r.id)).toEqual(ISSUES.slice(239).map((r) => r.id));
  });

  it("issues: drops pull requests when issuesIncludePulls is false", async () => {
    const { t, handler } = setup({ resources: ["issues"], issuesIncludePulls: false });
    t.state.fetch.on(/\/issues\?/, issuesApi);
    const run = await t.runPipelineSource(handler, { resource: "issues" });
    // At least once: the boundary of each page comes again, so count ids.
    expect(new Set(run.records.map((r) => r.id)).size).toBe(200);
    expect(run.records.some((r) => "pull_request" in r)).toBe(false);
  });

  it("commits: reads in full by default, as airway does", async () => {
    const { t, handler } = setup({ resources: ["commits"], since: "2026-03-01T00:00:00Z" });
    t.state.fetch.on(/\/commits\?/, {
      body: JSON.stringify([{ sha: "a", commit: { committer: { date: "2026-03-02T00:00:00Z" } } }])
    });
    const run = await t.runPipelineSource(handler, {
      resource: "commits",
      cursor: { since: "2026-03-05T00:00:00Z" }
    });
    expect(paramsOf(t.state.fetch.received[0].url).since).toBeUndefined();
    expect(run.records.map((r) => r.sha)).toEqual(["a"]);
    expect(run.cursor).toBeNull();
  });

  it("commits: with incrementalCommits, sends since and reads newest first", async () => {
    const { t, handler } = setup({
      resources: ["commits"],
      since: "2026-03-01T00:00:00Z",
      incrementalCommits: true
    });
    t.state.fetch.on(/\/commits\?/, {
      body: JSON.stringify([
        { sha: "b", commit: { committer: { date: "2026-03-03T00:00:00Z" } } },
        { sha: "a", commit: { committer: { date: "2026-03-02T00:00:00Z" } } }
      ])
    });
    const run = await t.runPipelineSource(handler, { resource: "commits" });
    expect(paramsOf(t.state.fetch.received[0].url).since).toBe("2026-03-01T00:00:00Z");
    expect(run.records.map((r) => r.sha)).toEqual(["b", "a"]);
    expect(run.cursor).toEqual({ since: "2026-03-03T00:00:00Z" });
  });

  it("retries a rate-limit 403 and refuses a plain 403", async () => {
    const limited = setup({ resources: ["branches"] });
    limited.t.state.fetch.on(/\/branches/, {
      status: 403,
      body: '{"message":"API rate limit exceeded for installation"}'
    });
    const a = await limited.t.runPipelineSource(limited.handler, { resource: "branches" });
    expect(a.failure).toMatchObject({ code: "source_failed", retryable: true });

    const denied = setup({ resources: ["branches"] });
    denied.t.state.fetch.on(/\/branches/, {
      status: 403,
      body: '{"message":"Resource not accessible"}'
    });
    const b = await denied.t.runPipelineSource(denied.handler, { resource: "branches" });
    expect(b.failure).toMatchObject({ retryable: false });
  });

  /** 200 stargazers on GitHub's paging: exactly two full pages, a `Link` header on each. */
  function stargazersApi(url: string) {
    const page = Number(paramsOf(url).page);
    const base = "https://api.github.com/repositories/1/stargazers?per_page=100";
    const rels = [
      ...(page < 2 ? [`<${base}&page=${page + 1}>; rel="next"`] : []),
      `<${base}&page=2>; rel="last"`
    ];
    return {
      body: JSON.stringify(Array.from({ length: 100 }, (_, i) => ({ id: (page - 1) * 100 + i }))),
      headers: { Link: rels.join(", ") }
    };
  }

  it("follows Link rel=next and stops without asking past a full last page", async () => {
    const { t, handler } = setup({ resources: ["stargazers"] });
    t.state.fetch.on(/\/stargazers\?/, stargazersApi);
    const run = await t.runPipelineSource(handler, { resource: "stargazers" });
    expect(run.failure).toBeUndefined();
    expect(run.records).toHaveLength(200);
    // Two requests: page 2's Link has no rel="next". By short pages it took a third.
    expect(t.state.fetch.received.map((r) => paramsOf(r.url).page)).toEqual(["1", "2"]);
  });

  it("keeps the page number from the Link URL in a small cursor, and an old cursor resumes", async () => {
    const { t, handler } = setup({ resources: ["stargazers"] });
    t.state.fetch.on(/\/stargazers\?/, stargazersApi);
    // A page of one request ends after page 1, so the cursor is where page 2 starts.
    const tight = await t.runPipelineSource(handler, {
      resource: "stargazers",
      limits: { recordsPerPage: 100 },
      maxPages: 1
    });
    expect(tight.pages[0].cursor).toEqual({ page: 2 });
    expect(JSON.stringify(tight.pages[0].cursor).length).toBeLessThan(100);

    // A page-number cursor stored before Link was read resumes at that page.
    const again = setup({ resources: ["stargazers"] });
    again.t.state.fetch.on(/\/stargazers\?/, stargazersApi);
    const resumed = await again.t.runPipelineSource(again.handler, {
      resource: "stargazers",
      cursor: { page: 2 }
    });
    expect(again.t.state.fetch.received.map((r) => paramsOf(r.url).page)).toEqual(["2"]);
    expect(resumed.records).toHaveLength(100);
    expect(resumed.cursor).toBeNull();
  });

  it("issues: Link ends the run, and the watermark still moves every page", async () => {
    const { t, handler } = setup({ resources: ["issues"] });
    t.state.fetch.on(/\/issues\?/, (url) => {
      const answer = issuesApi(url);
      const full = (JSON.parse(answer.body) as unknown[]).length === 100;
      const next = full ? `<${url.replace(/page=\d+/, "page=2")}>; rel="next"` : "";
      return {
        ...answer,
        headers: { link: next || '<https://api.github.com/x?page=1>; rel="first"' }
      };
    });
    const run = await t.runPipelineSource(handler, { resource: "issues" });
    expect(run.failure).toBeUndefined();
    expect(new Set(run.records.map((r) => r.id)).size).toBe(250);
    expect(run.cursor).toEqual({ since: ISSUES[249].updated_at });
  });

  it("refuses a Link next URL on another origin, so the token stays with GitHub", async () => {
    const { t, handler } = setup({ resources: ["tags"] });
    t.state.fetch.on(/\/tags\?/, {
      body: JSON.stringify([{ name: "v1" }]),
      headers: { link: '<https://evil.example/tags?page=2>; rel="next"' }
    });
    const run = await t.runPipelineSource(handler, { resource: "tags" });
    expect(run.failure).toMatchObject({ retryable: false });
    expect(run.failure?.message).toContain("Link header");
  });

  it("falls back to page numbers when the Link next URL carries no page", async () => {
    const { t, handler } = setup({ resources: ["tags"] });
    t.state.fetch.on(/\/tags\?/, (url) => {
      const page = Number(paramsOf(url).page);
      return {
        body: JSON.stringify(
          Array.from({ length: page < 2 ? 100 : 3 }, (_, i) => ({ name: `v${page}.${i}` }))
        ),
        headers: { link: '<https://api.github.com/repositories/1/tags?after=abc>; rel="next"' }
      };
    });
    const run = await t.runPipelineSource(handler, { resource: "tags" });
    expect(run.failure).toBeUndefined();
    expect(run.records).toHaveLength(103);
    expect(t.state.fetch.received.map((r) => paramsOf(r.url).page)).toEqual(["1", "2"]);
  });

  it("serves airway's resource names, and refuses an unknown one", () => {
    expect(Object.keys(githubSource({ owner: "a", repo: "b" }).resources)).toEqual([
      "issues",
      "pull_requests",
      "comments",
      "commits",
      "releases",
      "tags",
      "branches",
      "contributors",
      "stargazers",
      "workflows"
    ]);
    expect(() => githubSource({ owner: "a", repo: "b", resources: ["nope" as never] })).toThrow(
      /unknown resource `nope`/
    );
  });
});

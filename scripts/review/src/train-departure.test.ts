import assert from "node:assert/strict";
import { test } from "node:test";
import { COMMENT_MARKER } from "./train.ts";
import type { DepartureApi } from "./train-departure.ts";
import { readLastDeparture } from "./train-departure.ts";

const BOT = "merge-train[bot]";
const SINCE = new Date("2026-12-03T08:00:00Z");
const at = (minutes: number) => new Date(SINCE.getTime() + minutes * 60_000).toISOString();

/** A fake API serving lists in pages of 100, as `--paginate` would, recording each path. */
function fakeApi(
  lists: Record<string, unknown[]>,
  prs: Record<string, unknown>,
  paths: string[]
): DepartureApi {
  return {
    list: async <T>(path: string) => {
      paths.push(path);
      const key = Object.keys(lists).find((k) => path.includes(k));
      return (key ? lists[key] : []) as T[];
    },
    get: async <T>(path: string) => {
      paths.push(path);
      return prs[path] as T;
    }
  };
}

test("a departure older than the newest 100 comments is still found", async () => {
  // The train's eject came first; 250 other comments landed after it.
  const comments = [
    {
      body: `${COMMENT_MARKER}\nMerge train: took it off`,
      created_at: at(10),
      user: { login: BOT }
    },
    ...Array.from({ length: 250 }, (_, i) => ({
      body: "review",
      created_at: at(20 + i),
      user: { login: "reviewer[bot]" }
    }))
  ];
  const paths: string[] = [];
  const got = await readLastDeparture(fakeApi({ "issues/comments": comments }, {}, paths), {
    repo: "o/r",
    label: "merge-train",
    botLogin: BOT,
    since: SINCE
  });
  assert.deepEqual(got, new Date(at(10)));
  // Bounded by time, not count: both reads carry `since`, neither a count-only window.
  const since = encodeURIComponent(SINCE.toISOString());
  for (const p of paths.filter((x) => x.includes("issues")))
    assert.ok(p.includes(`since=${since}`), p);
  assert.ok(!paths.some((p) => /per_page=10\b|sort=created/.test(p)));
});

test("merges count only for PRs closed since the oldest label, merged by the App", async () => {
  const closed = [
    { number: 1, closed_at: at(30), pull_request: {} },
    { number: 2, closed_at: at(-60), pull_request: {} },
    { number: 3, closed_at: at(40), pull_request: {} }
  ];
  const prs = {
    "repos/o/r/pulls/1": { merged_at: at(30), merged_by: { login: BOT } },
    "repos/o/r/pulls/2": { merged_at: at(-60), merged_by: { login: BOT } },
    "repos/o/r/pulls/3": { merged_at: at(40), merged_by: { login: "alice" } }
  };
  const paths: string[] = [];
  const got = await readLastDeparture(fakeApi({ "issues?state=closed": closed }, prs, paths), {
    repo: "o/r",
    label: "merge-train",
    botLogin: BOT,
    since: SINCE
  });
  assert.deepEqual(got, new Date(at(30)));
  assert.ok(!paths.includes("repos/o/r/pulls/2"), "a PR closed before the window is not read");
});

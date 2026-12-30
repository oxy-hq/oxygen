// `githubSource`: one repository's issues, pull requests, comments, commits and
// more, as pipeline source handlers built on `restSource`.
//
// ```ts
// import { definePipelineSource } from "@oxy-hq/sdk/pipelines";
// import { githubSource } from "@oxy-hq/sdk/sources";
//
// export default definePipelineSource({
//   timeoutSeconds: 300,
//   ...githubSource({ tokenEnv: "GITHUB_TOKEN", owner: "acme", repo: "web",
//                     resources: ["issues", "pull_requests", "commits"] }),
// });
// ```
//
// Resource names, paths, `per_page=100` and `state=all` follow airway's
// `github_source`, so a pipeline moved from the Rust connector keeps its tables.
// Pages follow the `Link` header's `rel="next"`, as airway does; the cursor
// keeps the page number from that URL (`{ page: 3 }`), so it stays small and a
// cursor stored before `Link` was read resumes as it is. From a server that
// sends no response headers, paging falls back to stopping on a short page.
// One difference: `issues`, `pull_requests` and `comments` are incremental,
// where airway reads every resource in full each run. `commits` is read in full, as airway does, unless
// `incrementalCommits` is set (see there for what that can miss).

import { RetryableSourceError } from "./http";
import { restSource } from "./rest";
import type { RestErrorContext, RestResource, RestSourceHandlers } from "./types";

/** The resources `githubSource` knows, by airway's names. */
export type GitHubResource =
  | "issues"
  | "pull_requests"
  | "comments"
  | "commits"
  | "releases"
  | "tags"
  | "branches"
  | "contributors"
  | "stargazers"
  | "workflows";

export const GITHUB_RESOURCES: readonly GitHubResource[] = [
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
];

export interface GitHubSourceConfig {
  /** The `ctx.env` key holding a token with read access to the repo (default `GITHUB_TOKEN`). */
  tokenEnv?: string;
  owner: string;
  repo: string;
  /** Which resources to serve (default all of {@link GITHUB_RESOURCES}). */
  resources?: readonly GitHubResource[];
  /**
   * `issues` returns pull requests too, as GitHub's API does (each has a
   * `pull_request` field). `false` drops them (default `true`).
   */
  issuesIncludePulls?: boolean;
  /** The first run's watermark for the incremental resources, ISO 8601 (default: all history). */
  since?: string;
  /**
   * Read `commits` incrementally, by `since` on the committer date (default
   * `false`: every run reads them all, as airway does). A commit whose
   * committer date is older than the last run, as a branch brought in by a
   * merge commit can carry, is then never loaded. Leave it off unless the repo
   * only squashes or rebases.
   */
  incrementalCommits?: boolean;
  /** For GitHub Enterprise Server: `https://github.acme.com/api/v3` (default `https://api.github.com`). */
  baseUrl?: string;
}

/** A second before `iso`: GitHub's `since` is compared to the second, so the boundary comes again. */
function secondBefore(iso: string): string {
  const t = Date.parse(iso);
  return Number.isFinite(t) ? new Date(t - 1000).toISOString().replace(".000Z", "Z") : iso;
}

/** GitHub answers a rate limit with 403 (or 429) and says so in the body: retry it. */
function check({ status, body }: RestErrorContext): void {
  if (status !== 403 && status !== 429) return;
  const message = typeof body === "string" ? body : (JSON.stringify(body) ?? "");
  if (/rate limit/i.test(message)) {
    throw new RetryableSourceError(
      `GitHub rate limit (${status}); the host retries with backoff`,
      status
    );
  }
}

const PAGE = { type: "page", size: 100, link: true } as const;

function resourcesFor(config: GitHubSourceConfig): Record<GitHubResource, RestResource> {
  const repo = `/repos/${encodeURIComponent(config.owner)}/${encodeURIComponent(config.repo)}`;
  const since = config.since;
  const updatedAsc = {
    field: "updated_at",
    param: "since",
    order: "asc",
    initial: since,
    toParam: secondBefore
  } as const;
  const list = (path: string, records?: string): RestResource => ({
    path: `${repo}${path}`,
    params: { state: "all" },
    paginate: PAGE,
    ...(records ? { records } : {})
  });
  return {
    issues: {
      ...list("/issues"),
      params: { state: "all", sort: "updated", direction: "asc" },
      incremental: updatedAsc,
      ...(config.issuesIncludePulls === false
        ? { map: (r) => ("pull_request" in r ? null : r) }
        : {})
    },
    pull_requests: {
      ...list("/pulls"),
      params: { state: "all", sort: "updated", direction: "desc" },
      incremental: { field: "updated_at", order: "desc", initial: since }
    },
    comments: {
      ...list("/issues/comments"),
      params: { sort: "updated", direction: "asc" },
      incremental: updatedAsc
    },
    commits: {
      ...list("/commits"),
      params: {},
      ...(config.incrementalCommits
        ? {
            incremental: {
              field: "commit.committer.date",
              param: "since",
              order: "desc",
              initial: since
            } as const
          }
        : {})
    },
    releases: list("/releases"),
    tags: list("/tags"),
    branches: list("/branches"),
    contributors: list("/contributors"),
    stargazers: list("/stargazers"),
    workflows: list("/actions/workflows", "workflows")
  };
}

/** Pipeline source handlers for one GitHub repository (module docs). */
export function githubSource(config: GitHubSourceConfig): RestSourceHandlers {
  if (!config.owner || !config.repo) {
    throw new Error("githubSource: `owner` and `repo` are required");
  }
  const all = resourcesFor(config);
  const chosen: Record<string, RestResource> = {};
  for (const name of config.resources ?? GITHUB_RESOURCES) {
    if (!(name in all)) {
      throw new Error(
        `githubSource: unknown resource \`${name}\`; it serves ${GITHUB_RESOURCES.join(", ")}`
      );
    }
    chosen[name] = all[name];
  }
  return restSource({
    baseUrl: config.baseUrl ?? "https://api.github.com",
    auth: { env: config.tokenEnv ?? "GITHUB_TOKEN" },
    headers: {
      Accept: "application/vnd.github+json",
      "X-GitHub-Api-Version": "2022-11-28",
      "User-Agent": "oxy-pipeline-source"
    },
    check,
    resources: chosen
  });
}

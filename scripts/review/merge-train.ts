#!/usr/bin/env node
// The merge train: one tick, run by .github/workflows/merge-train.yaml from the default
// branch. Reads only the GitHub API; never checks out or runs a PR's code. The decisions
// are src/train.ts, the tick src/train-tick.ts, the settings .github/merge-train.yml.
// internal-docs/code-review.md, "Merge train", says how to use it.
//
//   node scripts/review/merge-train.ts                    dry run of the queue (the default)
//   node scripts/review/merge-train.ts --live             act: build a candidate, update-branch,
//                                                         merge, eject
//   node scripts/review/merge-train.ts --prs 4901,4902    dry run: what the train would
//                                                         decide for each, were it at the head
//   node scripts/review/merge-train.ts --all-open         the same for every open PR into main
//
// MERGE_TRAIN_DRY_RUN=1 forces a dry run even with --live. Nothing writes without --live,
// so a local `gh` login that can merge is safe to run this with.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { api, GhApiError, getFileIfExists } from "./src/github.ts";
import type {
  CheckRun,
  FileChange,
  GitCommit,
  HeadReview,
  LabelEvent,
  MainDelta,
  StatusEntry,
  StatusRun
} from "./src/train.ts";
import { parseTrainConfig } from "./src/train-config.ts";
import { readLastDeparture } from "./src/train-departure.ts";
import type { PrDetails, TrainReader, TrainWriter } from "./src/train-tick.ts";
import { isDryRun, survey, tick, WriteError, writerFor } from "./src/train-tick.ts";

const { values: args } = parseArgs({
  options: {
    repo: { type: "string", default: process.env.GITHUB_REPOSITORY },
    config: {
      type: "string",
      default: join(dirname(fileURLToPath(import.meta.url)), "../../.github/merge-train.yml")
    },
    live: { type: "boolean", default: false },
    prs: { type: "string" },
    "all-open": { type: "boolean", default: false },
    "run-url": { type: "string", default: process.env.RUN_URL },
    // The train App's own login (`<slug>[bot]`): only its merges and comments mark a
    // departure. Unset (a local or dry run without the App), no departure is trusted.
    "bot-login": { type: "string", default: process.env.MERGE_TRAIN_BOT_LOGIN }
  }
});

const repo = args.repo ?? "";
if (!repo) throw new Error("--repo (or GITHUB_REPOSITORY) is required");
const dryRun = isDryRun(args.live ?? false, process.env);
const cfg = parseTrainConfig(readFileSync(args.config, "utf8"));
const log = (line: string) => console.log(line);

// --- The API, read side -------------------------------------------------------------------

interface RestPr {
  number: number;
  title: string;
  draft: boolean;
  mergeable_state: string;
  changed_files: number;
  merged: boolean;
  user: { login: string };
  head: { sha: string; repo: { full_name: string } | null };
  base: { ref: string; repo: { full_name: string; default_branch: string } };
}

interface Compare {
  ahead_by: number;
  files?: FileChange[];
}

/** The compare API lists at most 300 files; a listing that long may be cut. */
const COMPARE_FILE_CAP = 300;

const reader: TrainReader = {
  async labeledPrs(label) {
    const issues = await api<{ number: number; pull_request?: unknown }[]>(
      `repos/${repo}/issues?state=open&labels=${encodeURIComponent(label)}&per_page=100`,
      { paginate: true }
    );
    return issues.filter((i) => i.pull_request).map((i) => i.number);
  },
  labelEvents: (n) =>
    api<LabelEvent[]>(`repos/${repo}/issues/${n}/events?per_page=100`, { paginate: true }),
  async pr(n): Promise<PrDetails> {
    const p = await api<RestPr>(`repos/${repo}/pulls/${n}`);
    const commit = await api<{ committer: { date: string } }>(
      `repos/${repo}/git/commits/${p.head.sha}`
    );
    return {
      number: p.number,
      title: p.title,
      author: p.user.login,
      draft: p.draft,
      fromFork: p.head.repo?.full_name !== p.base.repo.full_name,
      baseRef: p.base.ref,
      defaultBranch: p.base.repo.default_branch,
      headSha: p.head.sha,
      mergeableState: p.mergeable_state,
      changedFiles: p.changed_files,
      headCommittedAt: new Date(commit.committer.date)
    };
  },
  prFiles: (n) =>
    api<FileChange[]>(`repos/${repo}/pulls/${n}/files?per_page=100`, { paginate: true }),
  async prCommits(n) {
    const list = await api<
      {
        commit: { message: string; author: { name?: string; email?: string } | null };
        author: { login: string } | null;
      }[]
    >(`repos/${repo}/pulls/${n}/commits?per_page=100`, { paginate: true });
    return list.map((c) => ({
      message: c.commit.message,
      authorName: c.commit.author?.name ?? null,
      authorEmail: c.commit.author?.email ?? null,
      login: c.author?.login ?? null
    }));
  },
  async mainSha(branch) {
    const ref = await api<{ object: { sha: string } }>(`repos/${repo}/git/ref/heads/${branch}`);
    return ref.object.sha;
  },
  async compare(head, main): Promise<MainDelta> {
    const c = await api<Compare>(`repos/${repo}/compare/${head}...${main}`);
    const files = c.files ?? [];
    return { behindBy: c.ahead_by, files, complete: files.length < COMPARE_FILE_CAP };
  },
  async checkRuns(sha) {
    const [pages, runPages] = await Promise.all([
      api<{ check_runs: (CheckRun & { check_suite?: { id: number } })[] }[]>(
        `repos/${repo}/commits/${sha}/check-runs?filter=all&per_page=100`,
        { paginate: true }
      ),
      api<
        {
          workflow_runs: {
            check_suite_id: number;
            path: string;
            event: string;
            created_at: string;
            head_branch: string | null;
          }[];
        }[]
      >(`repos/${repo}/actions/runs?head_sha=${sha}&per_page=100`, { paginate: true })
    ]);
    // Which workflow run made each check run (file and trigger): its check suite is that run's.
    const workflowOf = new Map(
      runPages
        .flatMap((p) => p.workflow_runs)
        .map((r) => [
          r.check_suite_id,
          {
            path: r.path,
            event: r.event,
            suiteId: r.check_suite_id,
            createdAt: r.created_at,
            headBranch: r.head_branch
          }
        ])
    );
    return pages.flatMap((p) =>
      p.check_runs.map((r) => ({ ...r, workflow: workflowOf.get(r.check_suite?.id ?? -1) ?? null }))
    );
  },
  async statuses(sha) {
    const list = await api<(StatusEntry & { target_url?: string | null })[]>(
      `repos/${repo}/commits/${sha}/statuses?per_page=100`,
      { paginate: true }
    );
    const runPrefix = `https://github.com/${repo}/actions/runs/`;
    // Each status's target_url, looked up as an Actions run of this repo (once per run id).
    const runs = new Map<string, Promise<StatusRun | null>>();
    const runOf = (url: string | null | undefined): Promise<StatusRun | null> => {
      const id = url?.startsWith(runPrefix)
        ? /^(\d+)(?:[/?#]|$)/.exec(url.slice(runPrefix.length))?.[1]
        : undefined;
      if (!id) return Promise.resolve(null);
      if (!runs.has(id))
        runs.set(
          id,
          api<{ path: string; event: string; head_branch: string | null }>(
            `repos/${repo}/actions/runs/${id}`
          ).then(
            (r) => ({ path: r.path, event: r.event, headBranch: r.head_branch }),
            // An unreadable run vouches for nothing.
            () => null
          )
        );
      return runs.get(id) ?? Promise.resolve(null);
    };
    return Promise.all(list.map(async (s) => ({ ...s, run: await runOf(s.target_url) })));
  },
  reviews: (n) =>
    api<HeadReview[]>(`repos/${repo}/pulls/${n}/reviews?per_page=100`, { paginate: true }),
  codeowners: async (branch) => (await getFileIfExists(repo, ".github/CODEOWNERS", branch)) ?? "",
  async isMerged(n) {
    return (await api<RestPr>(`repos/${repo}/pulls/${n}`)).merged;
  },
  async lastDeparture(label, since) {
    const botLogin = args["bot-login"];
    if (!botLogin) return null;
    return readLastDeparture(
      {
        list: <T>(path: string) => api<T[]>(path, { paginate: true }),
        get: <T>(path: string) => api<T>(path)
      },
      { repo, label, botLogin, since }
    );
  },
  async branchSha(branch) {
    try {
      return await reader.mainSha(branch);
    } catch (e) {
      if (e instanceof GhApiError && e.status === 404) return null;
      throw e;
    }
  },
  async commit(sha): Promise<GitCommit> {
    const c = await api<{
      sha: string;
      tree: { sha: string };
      parents: { sha: string }[];
      message: string;
      committer: { date: string };
    }>(`repos/${repo}/git/commits/${sha}`);
    return {
      sha: c.sha,
      tree: c.tree.sha,
      parents: c.parents.map((p) => p.sha),
      message: c.message,
      date: c.committer.date
    };
  }
};

// --- The API, write side ------------------------------------------------------------------

async function write<T = unknown>(
  path: string,
  method: "PUT" | "DELETE" | "POST",
  body?: unknown
): Promise<T> {
  try {
    return await api<T>(path, body === undefined ? { method } : { method, body });
  } catch (e) {
    if (e instanceof GhApiError) throw new WriteError(e.message, e.status);
    throw e;
  }
}

const liveWriter: TrainWriter = {
  async updateBranch(n, sha) {
    await write(`repos/${repo}/pulls/${n}/update-branch`, "PUT", { expected_head_sha: sha });
    log(`  updated #${n} with main`);
  },
  // No commit title: the repo's squash default (the PR title and number) applies. A body,
  // when given, replaces GitHub's default body; the train rebuilds that default into it
  // (src/train.ts, squashBody), so only the tested trailer is added.
  async merge(n, sha, method, body) {
    await write(`repos/${repo}/pulls/${n}/merge`, "PUT", {
      sha,
      merge_method: method,
      ...(body ? { commit_message: body } : {})
    });
    log(`  merged #${n} by ${method} at ${sha}`);
  },
  async removeLabel(n, label) {
    try {
      await write(`repos/${repo}/issues/${n}/labels/${encodeURIComponent(label)}`, "DELETE");
    } catch (e) {
      // Already gone (a person took it off): the PR is off the train either way.
      if (!(e instanceof WriteError && e.status === 404)) throw e;
    }
  },
  async comment(n, body) {
    await write(`repos/${repo}/issues/${n}/comments`, "POST", { body });
  },
  // Delete, then create: the train resets the candidate to main this way, then merges its
  // members onto it (`mergeInto`). The reset brings no new commit, so it starts no CI run
  // (ci.yaml's push trigger has `paths-ignore`); each merge does. ci.yaml finds its diff
  // base from main, not from `before`.
  async setBranch(branch, sha) {
    if (!branch.startsWith("merge-train/")) throw new Error(`refusing to move ${branch}`);
    try {
      await write(`repos/${repo}/git/refs/heads/${branch}`, "DELETE");
    } catch (e) {
      // 422 "Reference does not exist": nothing to delete.
      if (!(e instanceof WriteError && (e.status === 404 || e.status === 422))) throw e;
    }
    await write(`repos/${repo}/git/refs`, "POST", { ref: `refs/heads/${branch}`, sha });
  },
  async mergeInto(branch, head, message) {
    // 201 with the merge commit; 204 (no body) when the branch already contains `head`.
    const c = await write<{ sha: string } | null | undefined>(`repos/${repo}/merges`, "POST", {
      base: branch,
      head,
      commit_message: message
    });
    return c?.sha ?? null;
  }
};

// --- Run ----------------------------------------------------------------------------------

async function openPrsIntoMain(): Promise<number[]> {
  const prs = await api<{ number: number; draft: boolean; base: { ref: string } }[]>(
    `repos/${repo}/pulls?state=open&per_page=100`,
    { paginate: true }
  );
  return prs.filter((p) => !p.draft && p.base.ref === "main").map((p) => p.number);
}

const opts = {
  now: new Date(),
  log,
  dryRun,
  ...(args["run-url"] ? { runUrl: args["run-url"] } : {})
};
log(`Merge train on ${repo}: ${dryRun ? "DRY RUN, nothing is written" : "live"}`);

if (args.prs || args["all-open"]) {
  if (!dryRun) throw new Error("--prs and --all-open are dry-run only");
  const prs = args.prs ? args.prs.split(",").map(Number) : await openPrsIntoMain();
  await survey(reader, cfg, prs, opts);
} else {
  await tick(reader, writerFor(dryRun, liveWriter, log), cfg, opts);
}

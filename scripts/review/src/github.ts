// The GitHub calls the pipeline makes, through `gh api` so auth is GH_TOKEN or the
// local `gh` login. Thin on purpose: logic lives in the pure modules. Response shapes
// are asserted at this boundary, the one place they enter the program.

import type { RunOptions, RunResult } from "./exec.ts";
import { run } from "./exec.ts";
import type {
  CommitStatus,
  IssueComment,
  PrFileListing,
  PrMeta,
  PrReview,
  ReviewComment,
  Thread
} from "./types.ts";

// --- One `gh api` call, and what a retry can fix --------------------------------------
//
// GitHub sometimes answers with an empty body. gh then exits 1 with "unexpected end of
// JSON input" and no HTTP code (PR #4780's gate died on a status post that way). A
// failure with an HTTP code under 500 is the request's fault (permissions, a bad sha),
// and a retry repeats it; anything else (5xx, 429, no code, an empty or cut-off body
// where one was due) is retried a bounded number of times. Only idempotent calls retry:
// a second comment or review after an ambiguous failure would post twice.

/** gh's failure, with the HTTP status when gh printed one. */
export class GhApiError extends Error {
  readonly status: number | null;
  readonly transient: boolean;
  constructor(message: string, status: number | null, transient: boolean) {
    super(message);
    this.name = "GhApiError";
    this.status = status;
    this.transient = transient;
  }
}

/** The status gh names in `gh: <message> (HTTP 422)`, or null when it names none. */
export function httpStatus(stderr: string): number | null {
  const m = /\(HTTP (\d{3})\)/.exec(stderr);
  return m?.[1] ? Number(m[1]) : null;
}

export const isTransientStatus = (status: number | null): boolean =>
  status === null || status === 429 || status >= 500;

export type Outcome = { ok: true; data: unknown } | { ok: false; error: GhApiError };

/**
 * What one finished `gh api` run means. `emptyOk`: an empty 2xx body is the answer (a
 * write); for a read, an empty body is a lost response, not an empty result.
 */
export function interpret(r: RunResult, emptyOk: boolean): Outcome {
  if (r.code !== 0) {
    const status = httpStatus(r.stderr);
    const reason = r.stderr.trim() || `gh exited ${r.code}`;
    return { ok: false, error: new GhApiError(reason, status, isTransientStatus(status)) };
  }
  if (!r.stdout.trim())
    return emptyOk
      ? { ok: true, data: null }
      : { ok: false, error: new GhApiError("empty response body", null, true) };
  try {
    return { ok: true, data: JSON.parse(r.stdout) };
  } catch (e) {
    const why = e instanceof Error ? e.message : String(e);
    return { ok: false, error: new GhApiError(`unparseable response: ${why}`, null, true) };
  }
}

export interface Transport {
  run: (cmd: string, args: readonly string[], opts: RunOptions) => Promise<RunResult>;
  sleep: (ms: number) => Promise<void>;
}

const defaultTransport: Transport = {
  run,
  sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms))
};

export const ATTEMPTS = 3;
/** 2s then 4s: short, so a retried status cannot land long after a newer run's. */
export const backoffMs = (attempt: number): number => 2000 * 2 ** (attempt - 1);

export interface CallPolicy {
  retry: boolean;
  emptyOk: boolean;
}

/** Run `gh <args>`, retrying a transient failure when the call is safe to repeat. */
export async function ghCall(
  args: readonly string[],
  input: string | undefined,
  { retry, emptyOk }: CallPolicy,
  transport: Transport = defaultTransport
): Promise<unknown> {
  const attempts = retry ? ATTEMPTS : 1;
  const what = `gh ${args.slice(0, 2).join(" ")}`;
  for (let attempt = 1; ; attempt++) {
    const opts: RunOptions = input === undefined ? { allowFail: true } : { input, allowFail: true };
    const outcome = interpret(await transport.run("gh", args, opts), emptyOk);
    if (outcome.ok) return outcome.data;
    const { error } = outcome;
    if (!error.transient || attempt >= attempts) {
      const tries = attempt > 1 ? ` after ${attempt} attempts` : "";
      const message = `${what} failed${tries}: ${error.message}`;
      throw new GhApiError(message, error.status, error.transient);
    }
    console.warn(`${what}: ${error.message}; retrying (${attempt}/${attempts})`);
    await transport.sleep(backoffMs(attempt));
  }
}

export interface ApiOptions {
  method?: "GET" | "POST" | "PATCH" | "PUT" | "DELETE";
  body?: unknown;
  paginate?: boolean;
  /** A POST that is safe to repeat (a commit status: the newest per context wins). */
  idempotent?: boolean;
}

/** One REST call. Exported for the merge train (`../merge-train.ts`), which writes with PUT and DELETE. */
export async function api<T>(
  path: string,
  { method = "GET", body, paginate = false, idempotent = false }: ApiOptions = {}
): Promise<T> {
  const args = ["api", path, "-H", "Accept: application/vnd.github+json"];
  if (method !== "GET") args.push("--method", method);
  if (paginate) args.push("--paginate", "--slurp");
  if (body !== undefined) args.push("--input", "-");
  const data = await ghCall(args, body === undefined ? undefined : JSON.stringify(body), {
    // A PUT (a merge, an update-branch) runs once, like a POST: a repeat after an
    // ambiguous failure could act twice. The caller re-reads the PR instead.
    retry: (method !== "POST" && method !== "PUT") || idempotent,
    emptyOk: method !== "GET"
  });
  return (paginate && Array.isArray(data) ? data.flat() : data) as T;
}

const list = <T>(path: string): Promise<T[]> => api<T[]>(path, { paginate: true });

interface GraphqlResponse<T> {
  data: T;
  errors?: { message: string }[];
}

/** `retry` for a query; a mutation runs once. */
async function graphql<T>(
  query: string,
  variables: Record<string, unknown>,
  retry = !query.trimStart().startsWith("mutation")
): Promise<T> {
  const input = JSON.stringify({ query, variables });
  const data = (await ghCall(["api", "graphql", "--input", "-"], input, {
    retry,
    emptyOk: false
  })) as GraphqlResponse<T>;
  if (data.errors?.length)
    throw new Error(`GraphQL: ${data.errors.map((e) => e.message).join("; ")}`);
  return data.data;
}

const ownerAndName = (repo: string): { owner: string; name: string } => {
  const [owner = "", name = ""] = repo.split("/");
  return { owner, name };
};

interface PrNode {
  number: number;
  title: string;
  body: string | null;
  isDraft: boolean;
  headRefOid: string;
  headRefName: string;
  baseRefOid: string;
  baseRefName: string;
  author: { login: string; __typename: string } | null;
  labels: { nodes: { name: string }[] };
}

/**
 * The PR fields the pipeline reads, in REST's shape, over GraphQL: its budget is
 * separate from the REST quota that every tool on an account shares.
 */
export async function getPr(repo: string, n: number): Promise<PrMeta> {
  const data = await graphql<{ repository: { pullRequest: PrNode } }>(
    `query($owner:String!,$name:String!,$n:Int!){repository(owner:$owner,name:$name){pullRequest(number:$n){
      number title body isDraft headRefOid headRefName baseRefOid baseRefName author{login __typename} labels(first:50){nodes{name}}}}}`,
    { ...ownerAndName(repo), n }
  );
  const p = data.repository.pullRequest;
  return {
    number: p.number,
    title: p.title,
    body: p.body,
    draft: p.isDraft,
    user: {
      login: p.author?.login ?? "ghost",
      type: p.author?.__typename === "Bot" ? "Bot" : "User"
    },
    labels: p.labels.nodes,
    head: { sha: p.headRefOid, ref: p.headRefName },
    base: { sha: p.baseRefOid, ref: p.baseRefName }
  };
}

export const listIssueComments = (repo: string, n: number) =>
  list<IssueComment>(`repos/${repo}/issues/${n}/comments?per_page=100`);
export const listReviewComments = (repo: string, n: number) =>
  list<ReviewComment>(`repos/${repo}/pulls/${n}/comments?per_page=100`);
export const listReviews = (repo: string, n: number) =>
  list<PrReview>(`repos/${repo}/pulls/${n}/reviews?per_page=100`);
export const listPrFiles = (repo: string, n: number) =>
  list<PrFileListing>(`repos/${repo}/pulls/${n}/files?per_page=100`);

export const createIssueComment = (repo: string, n: number, body: string) =>
  api<IssueComment>(`repos/${repo}/issues/${n}/comments`, { method: "POST", body: { body } });
export const updateIssueComment = (repo: string, id: number, body: string) =>
  api<IssueComment>(`repos/${repo}/issues/comments/${id}`, { method: "PATCH", body: { body } });

export const replyToReviewComment = (repo: string, n: number, commentId: number, body: string) =>
  api<ReviewComment>(`repos/${repo}/pulls/${n}/comments/${commentId}/replies`, {
    method: "POST",
    body: { body }
  });
export const createReview = (repo: string, n: number, review: Record<string, unknown>) =>
  api<{ id: number }>(`repos/${repo}/pulls/${n}/reviews`, { method: "POST", body: review });

/** Set a commit status, retried: a lost response says nothing about whether it was set. */
export async function setStatus(
  repo: string,
  sha: string,
  status: CommitStatus & { context: string; target_url?: string | undefined }
): Promise<void> {
  try {
    await api<unknown>(`repos/${repo}/statuses/${sha}`, {
      method: "POST",
      body: status,
      idempotent: true
    });
  } catch (e) {
    const why = e instanceof Error ? e.message : String(e);
    const what = `the ${status.context} status (${status.state}) on ${sha}`;
    throw new Error(`Could not set ${what}: ${why}`, { cause: e });
  }
}

/** The merge base of a PR: what its diff is against, which the base branch tip is not. */
export const mergeBase = (repo: string, base: string, head: string) =>
  api<{ merge_base_commit: { sha: string } }>(
    `repos/${repo}/compare/${encodeURIComponent(base)}...${encodeURIComponent(head)}`
  ).then((r) => r.merge_base_commit.sha);

export const getFile = (repo: string, path: string, ref: string) =>
  api<{ content: string }>(`repos/${repo}/contents/${path}?ref=${encodeURIComponent(ref)}`).then(
    (r) => Buffer.from(r.content, "base64").toString("utf8")
  );

/**
 * A file at a ref, or null when it is not there (404). Any other failure throws: a
 * verdict must not read "the file is absent" into a request that merely failed.
 */
export const getFileIfExists = (repo: string, path: string, ref: string) =>
  getFile(repo, path, ref).catch((e: unknown) => {
    if (e instanceof GhApiError && e.status === 404) return null;
    throw e;
  });

interface ThreadPage {
  repository: {
    pullRequest: {
      reviewThreads: {
        pageInfo: { hasNextPage: boolean; endCursor: string | null };
        nodes: { id: string; isResolved: boolean; comments: { nodes: { databaseId: number }[] } }[];
      };
    };
  };
}

/** Review threads with the database id of their first comment, to resolve them later. */
export async function listReviewThreads(repo: string, n: number): Promise<Thread[]> {
  const threads: Thread[] = [];
  let after: string | null = null;
  for (;;) {
    const data: ThreadPage = await graphql<ThreadPage>(
      `query($owner:String!,$name:String!,$n:Int!,$after:String){repository(owner:$owner,name:$name){pullRequest(number:$n){
        reviewThreads(first:100,after:$after){pageInfo{hasNextPage endCursor}
          nodes{id isResolved comments(first:1){nodes{databaseId}}}}}}}`,
      { ...ownerAndName(repo), n, after }
    );
    const page = data.repository.pullRequest.reviewThreads;
    for (const t of page.nodes)
      threads.push({
        id: t.id,
        resolved: t.isResolved,
        firstComment: t.comments.nodes[0]?.databaseId
      });
    if (!page.pageInfo.hasNextPage) return threads;
    after = page.pageInfo.endCursor;
  }
}

export const resolveThread = (threadId: string) =>
  graphql<unknown>(
    `mutation($id:ID!){resolveReviewThread(input:{threadId:$id}){thread{isResolved}}}`,
    { id: threadId }
  );

export const minimizeComment = (nodeId: string) =>
  graphql<unknown>(
    `mutation($id:ID!){minimizeComment(input:{subjectId:$id,classifier:OUTDATED}){minimizedComment{isMinimized}}}`,
    {
      id: nodeId
    }
  );

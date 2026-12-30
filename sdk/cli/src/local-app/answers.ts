/**
 * Where a page's answers come from when there is no platform behind it.
 *
 * Every command that opens an app on this machine gives its page the same
 * frame (who is looking, which apps there are) and takes the data from one
 * {@link AnswerSource}: rows made up from the app's own data model
 * (`sample-data/`), or answers kept from an earlier look (`recording.ts`).
 */

import type { LocalApp } from "./app.js";
import type { DataCall } from "./calls.js";

/** What the data model and SQL answer with. */
export interface Rows {
  columns: string[];
  rows: unknown[][];
  truncated?: boolean;
}

export interface Answer {
  status: number;
  /** What the page reads. For a function: what it returned. */
  json?: unknown;
  /** A function that threw: the run itself failed, and there is no answer to read. */
  thrown?: string;
}

/** Answers one call, or `undefined` when it has nothing to say about it. */
export type AnswerSource = (call: DataCall) => Promise<Answer | undefined>;

export const rowsAnswer = (rows: Rows): Answer => ({
  status: 200,
  json: { columns: rows.columns, rows: rows.rows, truncated: rows.truncated ?? false }
});

export const messageOf = (cause: unknown): string =>
  cause instanceof Error ? cause.message : String(cause);

export const refusal = (status: number, message: string): Answer => ({
  status,
  json: { error: message, message }
});

export const isRows = (json: unknown): json is Rows =>
  typeof json === "object" &&
  json !== null &&
  Array.isArray((json as Rows).columns) &&
  Array.isArray((json as Rows).rows);

/** The first source that has an answer gives it. */
export const firstOf =
  (...sources: AnswerSource[]): AnswerSource =>
  async (call) => {
    for (const source of sources) {
      const answer = await source(call);
      if (answer) return answer;
    }
    return undefined;
  };

/** Who the page is told it is. No such app exists, on any deployment. */
export const LOCAL_IDS = {
  appId: "00000000-0000-4000-8000-000000000001",
  orgId: "00000000-0000-4000-8000-000000000002",
  projectId: "00000000-0000-4000-8000-000000000003"
} as const;

/** The person looking at the page, on every command that opens an app here. */
export const LOCAL_PERSON = {
  id: "00000000-0000-4000-8000-0000000000aa",
  name: "Sam Sample",
  email: "sam@example.com"
} as const;

function frameContext(app: LocalApp): unknown {
  return {
    workspace: { id: LOCAL_IDS.projectId, name: app.orgSlug },
    org: { id: LOCAL_IDS.orgId, slug: app.orgSlug, name: app.orgSlug },
    logo_url: null,
    apps: [
      {
        id: LOCAL_IDS.appId,
        name: app.name,
        slug: app.slug,
        url: app.basePath,
        icon_url: null,
        default_agent: null
      }
    ],
    links: { home: "/", threads: "/threads" },
    user: {
      ...LOCAL_PERSON,
      kind: "member",
      picture: null,
      reach: { kind: "all", all: true, locations: [] }
    },
    mode: "light",
    ask_enabled: false
  };
}

/** The frame's questions, the most exact first, and what each is told. */
const FRAME: Array<[says: RegExp, told: (app: LocalApp) => unknown]> = [
  [/^shell-context\/mode/, () => ({ mode: "light" })],
  [/^shell-context/, frameContext],
  [/^\/api\/frontline\/device$/, () => ({ bound: false })],
  [/unread/, () => ({ unread: 0 })],
  [/notifications/, () => ({ items: [], next_cursor: null, unread: 0 })]
];

/** What the frame around every app asks for, answered for {@link LOCAL_PERSON}: nobody gave them any work yet. */
export const frameAnswers =
  (app: LocalApp): AnswerSource =>
  async ({ kind, name, method, path }) => {
    if (kind === "beacon") return { status: 204 };
    if (method === "GET" && path === "/api/work") return { status: 200, json: [] };
    const told = kind === "frame" ? FRAME.find(([says]) => says.test(name))?.[1] : undefined;
    return told && { status: 200, json: told(app) };
  };

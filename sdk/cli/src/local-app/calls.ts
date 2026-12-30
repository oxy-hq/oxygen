/**
 * What a running page asks the platform for, told apart by address.
 *
 * The addresses are the SDK's (`custom-app/semantic-load.ts`, `query-cache.ts`,
 * `use-function-query.tsx`) and the two an app with its own data hook uses:
 * `/api/<project>/semantic` and `/api/<project>/sql/query`, which answer with
 * the header as the first row.
 */

export type CallKind =
  /** A question to the data model. */
  | "semantic"
  /** SQL the page sends itself. */
  | "sql"
  /** One of the app's own server functions. */
  | "function"
  /** What the frame around every app asks: who is looking, which apps there are. */
  | "frame"
  /** Usage events and beacons. Nothing on the screen comes from them. */
  | "beacon"
  /** Anything else the platform answers. */
  | "other";

export interface DataCall {
  kind: CallKind;
  /** The function's name, or the address after the project. */
  name: string;
  method: string;
  path: string;
  /** With its `?`; empty when there is none. */
  query: string;
  /** Parsed when it is JSON, else the text. `undefined` when none was sent. */
  body: unknown;
  /** The answer's first row is its header: the shape of the older addresses. */
  headerRow?: boolean;
}

type Named = Pick<DataCall, "kind" | "name" | "headerRow">;

/** `semantic-query` under `/api/projects/<id>/`, or `semantic` under `/api/<id>/`. */
const PROJECT = /^\/api\/(?:projects\/)?[0-9a-f-]{36}\/(.+)$/;

const BEACON = /(?:^|\/)(?:events|beacon|presence|survey)$/;

function inProject(rest: string): Named {
  if (rest === "semantic-query") return { kind: "semantic", name: rest };
  if (rest === "semantic") return { kind: "semantic", name: rest, headerRow: true };
  if (rest === "query") return { kind: "sql", name: rest };
  if (rest === "sql/query") return { kind: "sql", name: rest, headerRow: true };
  if (rest.startsWith("shell-context")) return { kind: "frame", name: rest };
  return { kind: BEACON.test(rest) ? "beacon" : "other", name: rest };
}

/** What `path` asks for; `undefined` when it is a page or a file of the app at `base`. */
export function callAt(path: string, base: string): Named | undefined {
  if (path.startsWith(`${base}fn/`)) return { kind: "function", name: path.slice(base.length + 3) };
  if (path.startsWith(`${base}__oxy/`)) return { kind: "beacon", name: path.slice(base.length) };
  const project = PROJECT.exec(path)?.[1];
  if (project !== undefined) return inProject(project);
  if (!path.startsWith("/api/")) return undefined;
  if (BEACON.test(path)) return { kind: "beacon", name: path };
  const frame = /^\/api\/(?:customer-apps|notifications|frontline|home)(?:\/|$)/.test(path);
  return { kind: frame ? "frame" : "other", name: path };
}

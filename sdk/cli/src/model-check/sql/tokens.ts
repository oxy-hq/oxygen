/**
 * SQL cut into words and signs, for any of the databases a data model reads.
 *
 * Only what every kind of SQL agrees on is told apart: words, quoted names,
 * texts, numbers, signs. Comments and white space are left out, so two texts
 * that differ in nothing else are the same list.
 */

export interface SqlToken {
  kind: "word" | "name" | "text" | "number" | "sign" | "template";
  /** As written; a word in small letters, a quoted name without its quotes. */
  text: string;
  start: number;
  end: number;
  /** For an opening bracket: how many tokens on its closing one stands. */
  span?: number;
}

const PATTERNS: [SqlToken["kind"] | "nothing", RegExp][] = [
  ["nothing", /\s+|--[^\n]*|\/\*[\s\S]*?\*\//y],
  ["template", /\{\{[\s\S]*?\}\}/y],
  ["word", /[\p{L}_][\p{L}\p{N}_$]*/uy],
  ["number", /(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?/y],
  ["name", /"(?:[^"]|"")*"|`[^`]*`/y],
  ["sign", /::|->>|->|=>|<=|>=|<>|!=|\|\||[\s\S]/y]
];

/** Where a text in quotes ends. Some databases take a backslash as an escape, and others do not. */
const PLAIN_TEXT = /'(?:[^']|'')*'|\$(\w*)\$[\s\S]*?\$\1\$/y;
const ESCAPED_TEXT = /'(?:[^'\\]|\\[\s\S]|'')*'|\$(\w*)\$[\s\S]*?\$\1\$/y;

function matchAt(pattern: RegExp, sql: string, at: number): string | undefined {
  pattern.lastIndex = at;
  return pattern.exec(sql)?.[0];
}

function cut(sql: string, text: RegExp): SqlToken[] {
  const tokens: SqlToken[] = [];
  let at = 0;
  while (at < sql.length) {
    const quoted = matchAt(text, sql, at);
    const [kind, found] = quoted
      ? (["text", quoted] as const)
      : (PATTERNS.map(([each, pattern]) => [each, matchAt(pattern, sql, at)] as const).find(
          ([, match]) => match
        ) as readonly [SqlToken["kind"] | "nothing", string]);
    const start = at;
    at += found.length;
    if (kind !== "nothing") tokens.push({ kind, text: spelled(kind, found), start, end: at });
  }
  return paired(tokens);
}

const OPENS = new Set(["(", "[", "{"]);
const CLOSES = new Set([")", "]", "}"]);

/** Tells every opening bracket how far away its closing one is. */
function paired(tokens: SqlToken[]): SqlToken[] {
  const open: number[] = [];
  for (const [at, { kind, text }] of tokens.entries()) {
    if (kind !== "sign") continue;
    if (OPENS.has(text)) open.push(at);
    if (!CLOSES.has(text)) continue;
    const from = open.pop();
    const opening = from === undefined ? undefined : tokens[from];
    if (opening && from !== undefined) opening.span = at - from;
  }
  return tokens;
}

/** The first bracket that has no other half. */
export function halfOpen(tokens: readonly SqlToken[]): SqlToken | undefined {
  const closed = new Set(tokens.map(({ span = 0 }, at) => at + span));
  return tokens.find(({ kind, text, span }, at) => {
    if (kind !== "sign") return false;
    return OPENS.has(text) ? !span : CLOSES.has(text) && !closed.has(at);
  });
}

function spelled(kind: SqlToken["kind"], found: string): string {
  if (kind === "word") return found.toLowerCase();
  if (kind === "name") return found.slice(1, -1).toLowerCase();
  return found === "!=" ? "<>" : found;
}

/** Whether every quote found its end. */
const isWhole = (tokens: SqlToken[]): boolean =>
  !tokens.some(({ kind, text }) => kind === "sign" && (text === "'" || text === '"'));

export const isWord = (token: SqlToken | undefined, ...words: string[]): boolean =>
  token?.kind === "word" && words.includes(token.text);

export const isName = (token: SqlToken | undefined): token is SqlToken =>
  token?.kind === "word" || token?.kind === "name";

export const isSign = (token: SqlToken | undefined, text: string): boolean =>
  token?.kind === "sign" && token.text === text;

/** The place of the bracket that closes the one at `at`; `at` itself for any other token. */
export const reaches = (tokens: readonly SqlToken[], at: number): number =>
  at + (tokens[at]?.span ?? 0);

/** Cut at every `sign` that stands in no bracket, or at every such `word`. */
export function split(tokens: readonly SqlToken[], at: string): SqlToken[][] {
  const parts: SqlToken[][] = [];
  let from = 0;
  for (let i = 0; i < tokens.length; i = reaches(tokens, i) + 1) {
    if (tokens[i]?.text !== at || tokens[i]?.kind === "text") continue;
    parts.push(tokens.slice(from, i));
    from = i + 1;
  }
  return [...parts, tokens.slice(from)].filter((part) => part.length > 0);
}

const KNOWN = new Map<string, SqlToken[]>();

export function sqlTokens(sql: string): SqlToken[] {
  const known = KNOWN.get(sql);
  if (known) return known;
  const plain = cut(sql, PLAIN_TEXT);
  const tokens = isWhole(plain) || !sql.includes("\\") ? plain : cut(sql, ESCAPED_TEXT);
  if (KNOWN.size > 5000) KNOWN.clear();
  KNOWN.set(sql, tokens);
  return tokens;
}

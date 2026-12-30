// Small helpers the sources share. Nothing here uses a global the function
// isolate lacks: no `URL`, `URLSearchParams`, `TextEncoder` or `Buffer`.

/** The value at a dot path (`response_metadata.next_cursor`), or `undefined`. */
export function at(value: unknown, path: string | undefined): unknown {
  if (path === undefined || path === "") return value;
  let here: unknown = value;
  for (const key of path.split(".")) {
    if (typeof here !== "object" || here === null) return undefined;
    here = (here as Record<string, unknown>)[key];
  }
  return here;
}

/** A field value as the string a watermark holds, or `undefined` when absent. */
export function asText(value: unknown): string | undefined {
  if (typeof value === "string" && value !== "") return value;
  if (typeof value === "number" && Number.isFinite(value)) return String(value);
  return undefined;
}

const NUMERIC = /^-?\d+(\.\d+)?$/;

/**
 * Order two watermark values: numbers (Slack's `"1700000000.000100"`) by
 * value, timestamps by instant (so `…00Z` and `…00.000Z` are equal), anything
 * else as text.
 */
export function compareValues(a: string, b: string): number {
  if (NUMERIC.test(a) && NUMERIC.test(b)) return Number(a) - Number(b);
  const ta = Date.parse(a);
  const tb = Date.parse(b);
  if (Number.isFinite(ta) && Number.isFinite(tb)) return ta - tb;
  return a < b ? -1 : a > b ? 1 : 0;
}

/** The later of two values, either of which may be missing. */
export function later(a: string | undefined, b: string | undefined): string | undefined {
  if (a === undefined) return b;
  if (b === undefined) return a;
  return compareValues(a, b) >= 0 ? a : b;
}

/** `?a=1&b=2` from pairs, each part URL-encoded; empty when there are none. */
export function query(pairs: [string, string][]): string {
  if (pairs.length === 0) return "";
  return `?${pairs.map(([k, v]) => `${encodeURIComponent(k)}=${encodeURIComponent(v)}`).join("&")}`;
}

/** `scheme://host[:port]` of an absolute http(s) URL, lower-cased, or `undefined`. */
export function originOf(url: string): string | undefined {
  const match = /^(https?:\/\/[^/?#]+)/i.exec(url);
  return match ? match[1].toLowerCase() : undefined;
}

/** `url` with `name=value` set, replacing any value it already had. */
export function withParam(url: string, name: string, value: string): string {
  const hash = url.indexOf("#");
  const base = hash >= 0 ? url.slice(0, hash) : url;
  const [path, search = ""] = base.split("?", 2);
  const key = encodeURIComponent(name);
  const kept = search.split("&").filter((part) => part !== "" && part.split("=")[0] !== key);
  kept.push(`${key}=${encodeURIComponent(value)}`);
  return `${path}?${kept.join("&")}`;
}

/** Text cut to `max` characters, with an ellipsis when cut. */
export function clip(text: string, max: number): string {
  const flat = text.replace(/\s+/g, " ").trim();
  return flat.length > max ? `${flat.slice(0, max - 1)}…` : flat;
}

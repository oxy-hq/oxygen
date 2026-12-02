import type { PublishToken } from "@/types/publishTokens";
import { kindInfo, type TokenRow } from "./tokenRows";

/**
 * What makes the token list findable at 100x: a name read for its distinguishing part, the
 * repeats one workflow mints folded into one line, a search over what an operator knows about a
 * token, and pages. Pure, so each rule is pinned by a test rather than by a screenshot.
 *
 * Prod listed 350 publish tokens, 340 of them minted by GitHub OIDC exchanges, each named
 * `github-oidc:<owner>/<repo>/<workflow>@<ref> env=<env>`. Cut at the column's width they all
 * read `github-oidc:oxy-hq/pokehouse-…`, the part that tells two apart was the part cut off, and
 * one deploy pipeline filled seven screens.
 */

/** A token's name as the list shows it: what tells it apart first, the rest after. */
export interface TokenNameParts {
  /** The part that distinguishes it: `oxy-hq/pokehouse-app`, or the whole name. */
  lead: string;
  /** What follows, quieter: `oxy-publish.yml@main · production`. `null` for a plain name. */
  tail: string | null;
  /** Who minted it, when the name says so: `GitHub OIDC`. */
  issuer: string | null;
}

const GITHUB_OIDC = /^github-oidc:([^/\s]+)\/([^/\s]+)\/(\S+?)@(\S+?)(?:\s+env=(\S+))?$/;

/** `refs/heads/main` → `main`, `refs/tags/v1.2` → `v1.2`; anything else as it is. */
const shortRef = (ref: string): string => ref.replace(/^refs\/(heads|tags)\//, "");

/** The last segment of a workflow path: `.github/workflows/oxy-publish.yml` → `oxy-publish.yml`. */
const basename = (path: string): string => path.slice(path.lastIndexOf("/") + 1);

export function describeTokenName(name: string): TokenNameParts {
  const oidc = GITHUB_OIDC.exec(name);
  if (!oidc) return { lead: name, tail: null, issuer: null };
  const [, owner, repo, workflow, ref, env] = oidc;
  const where = `${basename(workflow)}@${shortRef(ref)}`;
  return {
    lead: `${owner}/${repo}`,
    tail: env ? `${where} · ${env}` : where,
    issuer: "GitHub OIDC"
  };
}

/**
 * Who holds a publish token. A person's minted one names them; an OIDC exchange names no person
 * (its name is the workflow), so it says so instead of leaving the column blank.
 */
export function publishOwner(token: PublishToken): string {
  if (token.created_by_email) return token.created_by_email;
  if (token.created_by === null) return "GitHub Actions";
  return "Unknown user";
}

/** Who holds a row's token, for the search and the Owner column alike. */
export const rowOwner = (row: TokenRow): string =>
  row.kind === "publish" ? publishOwner(row.token) : row.token.owner.label;

/**
 * Tokens one machine identity minted, one per run: the same OIDC workflow name on every row.
 * Only a publish token whose name says an issuer minted it groups; a person's tokens never do,
 * however alike their names, because each is a credential someone chose to make.
 */
export function groupKey(row: TokenRow): string | null {
  if (row.kind !== "publish") return null;
  return describeTokenName(row.name).issuer ? `publish:${row.name}` : null;
}

export type TokenEntry =
  | { type: "token"; key: string; row: TokenRow }
  | {
      type: "group";
      key: string;
      name: TokenNameParts;
      /** In the order they came: live first, newest first. */
      rows: TokenRow[];
      live: number;
      /** The most recent use of any of them, or `null` when none was used. */
      lastUsedAt: string | null;
    };

const lastUsed = (row: TokenRow): string | null => row.token.last_used_at ?? null;

/** The latest of some timestamps, compared as instants (offsets differ in spelling). */
const latest = (times: string[]): string | null =>
  times.reduce<string | null>(
    (best, t) => (best === null || Date.parse(t) > Date.parse(best) ? t : best),
    null
  );

/**
 * The list as lines: a token on its own, or the run of tokens one machine identity minted
 * folded into one. A group stands where its first (newest live) member stood, and forms only
 * from two members: one token behind a "×1" line is a click for nothing.
 */
export function groupRows(rows: TokenRow[]): TokenEntry[] {
  const members = new Map<string, TokenRow[]>();
  for (const row of rows) {
    const key = groupKey(row);
    if (key) members.set(key, [...(members.get(key) ?? []), row]);
  }
  const entries: TokenEntry[] = [];
  const placed = new Set<string>();
  for (const row of rows) {
    const key = groupKey(row);
    const group = key ? (members.get(key) ?? []) : [];
    if (!key || group.length < 2) {
      entries.push({ type: "token", key: `${row.kind}:${row.id}`, row });
      continue;
    }
    if (placed.has(key)) continue;
    placed.add(key);
    const used = group.map(lastUsed).filter((t): t is string => t !== null);
    entries.push({
      type: "group",
      key,
      name: describeTokenName(row.name),
      rows: group,
      live: group.filter((r) => r.live).length,
      lastUsedAt: latest(used)
    });
  }
  return entries;
}

/** Everything an operator might know a token by: its name, prefix, holder, kind and app. */
function haystack(row: TokenRow): string {
  const parts = [row.name, rowOwner(row), kindInfo(row.kind).label];
  if (row.kind === "publish") {
    parts.push(row.token.token_prefix, row.token.app_ref ?? "");
  } else {
    parts.push(
      row.token.display_prefix,
      ...row.token.grants.flatMap((g) => [g.org_name, g.workspace_name ?? "", g.app_name ?? ""])
    );
  }
  return parts.join("\n").toLowerCase();
}

/**
 * The rows a search leaves, in the order they came. Every word must match somewhere, so
 * "pokehouse production" finds that workflow's tokens without the exact spelling between.
 */
export function searchRows(rows: TokenRow[], query: string): TokenRow[] {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return rows;
  return rows.filter((row) => {
    const text = haystack(row);
    return words.every((w) => text.includes(w));
  });
}

export const TOKENS_PAGE_SIZE = 50;

export interface EntryPage {
  entries: TokenEntry[];
  /** 1-based, clamped into range: a page past the end shows the last one. */
  page: number;
  pages: number;
  total: number;
}

/** One page of lines. A group is one line, whatever it holds. */
export function pageEntries(
  entries: TokenEntry[],
  page: number,
  size: number = TOKENS_PAGE_SIZE
): EntryPage {
  const pages = Math.max(1, Math.ceil(entries.length / size));
  const current = Math.min(Math.max(1, Math.floor(page) || 1), pages);
  return {
    entries: entries.slice((current - 1) * size, current * size),
    page: current,
    pages,
    total: entries.length
  };
}

import { apiBaseURL } from "@/services/env";
import { apiClient } from "./axios";

/**
 * The one pagination contract of the staff console, client side.
 *
 * A paged admin list answers a **bare JSON array** with a `Link` header
 * (`oxy_surface_core::pagination::Paged` on the server): `rel="next"` when another page
 * exists, `rel="first"` always, and `x-total-count` when the server counts. The next
 * page's URL carries the filters forward, so a caller follows it instead of building
 * page numbers — the console had both 0- and 1-indexed `page` under the same name.
 *
 * Every admin list reads its pages through here. `adminListGuard.test.ts` fails a
 * second `Link` parser anywhere else in `src`.
 */
export interface AdminListPage<T> {
  items: T[];
  /** The next page's URL from `Link: rel="next"`, or `null` on the last page. */
  next: string | null;
  /** `x-total-count`, or `null` when the server does not count this list. */
  total: number | null;
}

/** A first page: an API path relative to the client's base URL, and its filters. */
export interface AdminListRequest {
  path: string;
  params?: object;
}

/** `<a>; rel="next", <b>; rel="first"` → `{ next: "a", first: "b" }`. */
export function parseLinkHeader(link: unknown): Record<string, string> {
  if (typeof link !== "string") return {};
  const rels: Record<string, string> = {};
  // The server form-encodes the query, so a comma inside a URL is `%2C`, never `,`.
  for (const part of link.split(",")) {
    const match = /<([^>]*)>\s*;\s*rel="?([^";\s]+)"?/.exec(part.trim());
    if (match) rels[match[2]] = match[1];
  }
  return rels;
}

/** Does a `Link` header offer a next page? */
export const hasNextLink = (link: unknown): boolean => parseLinkHeader(link).next !== undefined;

/** `x-total-count` as a number, or `null` when absent or not a number. */
export function totalCount(headers: Record<string, unknown> | undefined): number | null {
  const raw = headers?.["x-total-count"];
  if (raw == null || raw === "") return null;
  const total = Number(raw);
  return Number.isFinite(total) ? total : null;
}

/**
 * A `Link` target as a path the API client takes. The server emits references
 * relative to the origin (`/api/admin/orgs-meta?page=1`) and the client's base URL
 * already ends in `/api`, so the prefix is dropped once.
 */
export function toApiPath(ref: string): string {
  const base = new URL(apiBaseURL, "http://localhost");
  const url = new URL(ref, base);
  const prefix = base.pathname.replace(/\/$/, "");
  const path =
    prefix && url.pathname.startsWith(`${prefix}/`)
      ? url.pathname.slice(prefix.length)
      : url.pathname;
  return `${path}${url.search}`;
}

/** One page out of a response's body and headers. */
export function readAdminPage<T>(
  data: T[],
  headers: Record<string, unknown> | undefined
): AdminListPage<T> {
  return {
    items: data,
    next: parseLinkHeader(headers?.link).next ?? null,
    total: totalCount(headers)
  };
}

/** Fetch a first page (`{ path, params }`) or follow a `Link` (`string`). */
export async function fetchAdminPage<T>(
  request: AdminListRequest | string
): Promise<AdminListPage<T>> {
  const res =
    typeof request === "string"
      ? await apiClient.get<T[]>(toApiPath(request))
      : await apiClient.get<T[]>(request.path, { params: request.params });
  return readAdminPage(res.data, res.headers as Record<string, unknown>);
}

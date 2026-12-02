import type { AuditEvent, AuditSearchParams } from "@/types/audit";

/**
 * What `/admin/audit`'s URL asks the server for. Pure, so the rules are pinned by tests:
 *
 * - **System actors are hidden by default.** An app writes an `app.oltp.write` row a minute
 *   (`system:app:<slug>`), so "the most recent 200" was about two hours of machine writes and
 *   no person. `?system=1` shows them again.
 * - **A date range** (`?since=` / `?until=`, `YYYY-MM-DD`, both days inclusive, in the viewer's
 *   time zone) reaches a week ago without paging through everything newer.
 * - **Pages** (`?page=`), offset by `AUDIT_PAGE_SIZE`; the server's `Link: rel="next"` says
 *   whether an older page exists. Everything is in the URL, so a view is a link.
 */

export const AUDIT_PAGE_SIZE = 100;

const DAY = /^\d{4}-\d{2}-\d{2}$/;

/** A `YYYY-MM-DD` that names a real day, or `null`. */
export function parseDay(value: string | null): string | null {
  if (!value || !DAY.test(value)) return null;
  const [y, m, d] = value.split("-").map(Number);
  const date = new Date(y, m - 1, d);
  return date.getFullYear() === y && date.getMonth() === m - 1 && date.getDate() === d
    ? value
    : null;
}

/** Local midnight at the start of `day`, as an instant; `offsetDays` moves it whole days. */
function startOfDay(day: string, offsetDays = 0): string {
  const [y, m, d] = day.split("-").map(Number);
  return new Date(y, m - 1, d + offsetDays).toISOString();
}

/** `?page=` as a 1-based page; anything else is the first. */
export function parsePage(value: string | null): number {
  const n = Number(value);
  return Number.isInteger(n) && n >= 1 ? n : 1;
}

export interface AuditUrlState {
  showSystem: boolean;
  since: string | null;
  until: string | null;
  page: number;
}

export function readAuditUrl(params: URLSearchParams): AuditUrlState {
  return {
    showSystem: params.get("system") === "1",
    since: parseDay(params.get("since")),
    until: parseDay(params.get("until")),
    page: parsePage(params.get("page"))
  };
}

export interface AuditTextFilters {
  q?: string;
  action?: string;
  outcome?: string;
  tokenId?: string;
}

/** The request for one page: the URL's state and the page's typed filters. */
export function auditRequest(url: AuditUrlState, text: AuditTextFilters): AuditSearchParams {
  return {
    q: text.q || undefined,
    action: text.action || undefined,
    outcome: text.outcome || undefined,
    token_id: text.tokenId,
    exclude_system: url.showSystem ? undefined : true,
    // The day `since` names starts at its local midnight; `until` is inclusive, so the window
    // ends at the next day's.
    since: url.since ? startOfDay(url.since) : undefined,
    until: url.until ? startOfDay(url.until, 1) : undefined,
    limit: AUDIT_PAGE_SIZE,
    offset: (url.page - 1) * AUDIT_PAGE_SIZE
  };
}

/** "101–200": which events of the filtered log this page holds. */
export function pageRange(page: number, shown: number): string {
  const first = (page - 1) * AUDIT_PAGE_SIZE + 1;
  return shown === 0 ? "none" : `${first}–${first + shown - 1}`;
}

/**
 * Who a row's scope is, in words: the org's name when the server knows it, else the start of
 * its id (an org since deleted, or a server that predates the name), a partner, or the platform.
 */
export function scopeLabel(e: AuditEvent): string {
  if (e.org_id) return e.org_name ?? `org·${e.org_id.slice(0, 6)}`;
  if (e.partner_id) return `ptnr·${e.partner_id.slice(0, 6)}`;
  return "platform";
}

// Shared admin-console helpers — the ones more than one admin page needs.
// Page-local helpers stay beside their page (see AdminInternalJobs/utils.ts).

/**
 * Format an ISO timestamp as a relative "5m ago" / "yesterday" string.
 * Returns "never" for null/undefined input.
 */
export function relativeTime(iso: string | null | undefined): string {
  if (!iso) {
    return "never";
  }
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) {
    return iso;
  }
  const seconds = Math.floor((Date.now() - d.getTime()) / 1000);
  if (seconds < 0) {
    return "just now";
  }
  if (seconds < 60) {
    return `${seconds}s ago`;
  }
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) {
    return `${minutes}m ago`;
  }
  const hours = Math.floor(minutes / 60);
  if (hours < 24) {
    return `${hours}h ago`;
  }
  const days = Math.floor(hours / 24);
  if (days < 30) {
    return `${days}d ago`;
  }
  return d.toLocaleDateString();
}

/**
 * The console's one number format: grouped thousands, always the same separator.
 *
 * Pages printed counts three ways — `154096 results` raw, `24,723` through
 * `toLocaleString()` (whose separator follows the operator's browser), and a hand-rolled
 * `n >= 1000 ? …k` here and there — so the same number read differently a click apart.
 * Fixed to `en-US` on purpose: operators compare numbers across pages and screenshots,
 * and a console shared in Slack should print one `24,723` for everyone.
 */
const COUNT_FORMAT = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 });

export function formatCount(n: number): string {
  return COUNT_FORMAT.format(n);
}

/** "1 install", "24,723 installs": a formatted count with its noun, never "1 installs". */
export function countOf(n: number, singular: string, plural = `${singular}s`): string {
  return `${formatCount(n)} ${n === 1 ? singular : plural}`;
}

/**
 * The one number format for a count: grouped thousands, always the same separator.
 *
 * Pages printed counts three ways — `154096 results` raw, `24,723` through
 * `toLocaleString()` (whose separator follows the operator's browser), and a hand-rolled
 * `n >= 1000 ? …k` here and there — so the same number read differently a click apart.
 * Fixed to `en-US` on purpose: people compare numbers across pages and screenshots,
 * and a page shared in Slack should print one `24,723` for everyone.
 */
const COUNT_FORMAT = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 });

export function formatCount(n: number): string {
  return COUNT_FORMAT.format(n);
}

/** "1 install", "24,723 installs": a formatted count with its noun, never "1 installs". */
export function countOf(n: number, singular: string, plural = `${singular}s`): string {
  return `${formatCount(n)} ${n === 1 ? singular : plural}`;
}

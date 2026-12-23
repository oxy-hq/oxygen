// The store_sales observation rules (Airdynamic design 9.2). Pure: no ctx, no random.
// Fill `ACTUAL` with the same member as the target's `actual:` in store_sales.dynamic.yml,
// then rebuild world.js (README.md).

const ACTUAL = "<net_sales_measure>";
const TARGET = "net_sales";
const DAY_MS = 86_400_000;

// Censor kinds (the wire's codes).
const EXACT = 0;
const RIGHT = 1;
const CLOSED = 5;
const MISSING = 4;
const UNSETTLED = 6;

interface Frame {
  length: number;
  series: string[];
  t: Int32Array;
  [col: string]: unknown;
}
interface Cx {
  params: { closed_dates?: string; min_hours?: number };
  settledThrough: number;
}

const RESERVED = new Set(["length", "series", "t"]);

// The business date of a grain step: days since 1970-01-01 in the world's timezone.
const dateOf = (t: number): string => new Date(t * DAY_MS).toISOString().slice(0, 10);

const closedDates = (cx: Cx): Set<string> =>
  new Set(
    String(cx.params.closed_dates ?? "")
      .split(",")
      .map((d) => d.trim())
      .filter((d) => d !== "")
  );

// Hours traded by "series|t", from the one auxiliary measure; absent without `aux`.
// The aux frame may be shorter than `rows`, so it is joined by key, not by position.
function hoursByKey(aux: Frame | undefined): Map<string, number> {
  const hours = new Map<string, number>();
  if (!aux) return hours;
  const col = Object.keys(aux).find((k) => !RESERVED.has(k));
  if (col === undefined) return hours;
  const values = aux[col] as ArrayLike<number>;
  for (let i = 0; i < aux.length; i++) {
    if (!Number.isNaN(values[i])) hours.set(`${aux.series[i]}|${aux.t[i]}`, values[i]);
  }
  return hours;
}

export function observe(rows: Frame, cx: Cx, aux?: Frame) {
  const n = rows.length;
  const actual = rows[ACTUAL] as ArrayLike<number>;
  const minHours = cx.params.min_hours ?? 4;
  const closed = closedDates(cx);
  const hours = hoursByKey(aux);
  const lo = new Float64Array(n);
  const hi = new Float64Array(n);
  const kind = new Uint8Array(n);
  for (let i = 0; i < n; i++) {
    const y = actual[i];
    const t = rows.t[i];
    const h = hours.get(`${rows.series[i]}|${t}`);
    lo[i] = y;
    hi[i] = y;
    if (Number.isNaN(y)) {
      kind[i] = MISSING;
      lo[i] = Number.NEGATIVE_INFINITY;
      hi[i] = Number.POSITIVE_INFINITY;
    } else if (t > cx.settledThrough) {
      kind[i] = UNSETTLED;
    } else if (closed.has(dateOf(t)) || h === 0) {
      kind[i] = CLOSED;
    } else if (h !== undefined && h < minHours) {
      kind[i] = RIGHT;
      hi[i] = Number.POSITIVE_INFINITY;
    } else {
      kind[i] = EXACT;
    }
  }
  return {
    length: n,
    series: rows.series,
    target: Array.from({ length: n }, () => TARGET),
    t: rows.t,
    lo,
    hi,
    kind
  };
}

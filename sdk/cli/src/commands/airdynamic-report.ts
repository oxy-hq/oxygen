/**
 * `oxyc airdynamic report <world> [--backfill] [--bars <file>]`: the scores and coverage a
 * world has earned, per producer and horizon, and with `--bars` a PASS or FAIL against a
 * frozen bars file (the Customer R pilot's is `crates/airdynamic/api/pilot/store_sales/bars.json`).
 *
 * Reads `GET …/worlds/{world}/scores` and `GET …/worlds/{world}/coverage`. `vwe` is the
 * value-weighted error: WAPE for a target with no `value_weight`. A FAIL exits 1.
 *
 * `--backfill` reads backfill scores instead of live ones; a bars file with `"backfill": true`
 * implies it.
 */

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { Context } from "../context/resolve.js";
import { CliError, ExitCode, usageError } from "../util/errors.js";
import { worldPath } from "./airdynamic.js";
import { call } from "./experiments-client.js";

export interface ScoreRow {
  target: string;
  producer: string;
  model_version: string;
  horizon: number;
  n: number;
  vwe: number | null;
  bias: number | null;
}

export interface CoverageRow {
  target: string;
  producer: string;
  model_version: string;
  horizon: number;
  level: number;
  n: number;
  coverage: number | null;
  coverage_lo: number;
  coverage_hi: number;
}

type Bound = [number, number];

export interface Bars {
  producer: string;
  target: string;
  backfill: boolean;
  level: number;
  min_n: number;
  horizons: { horizon: number; spike_h: number; vwe: Bound; coverage: Bound }[];
}

export interface Verdict {
  pass: boolean;
  /** `h=1` (Airdynamic horizon 0), with the model version when the row has one. */
  label: string;
  text: string;
}

const isBound = (v: unknown): v is Bound =>
  Array.isArray(v) && v.length === 2 && v.every((x) => typeof x === "number");

/** The bars file, validated; a malformed one is a usage error before any request. */
export function readBars(path: string, cwd: string): Bars {
  const file = resolve(cwd, path);
  let doc: Partial<Bars>;
  try {
    doc = JSON.parse(readFileSync(file, "utf8")) as Partial<Bars>;
  } catch (cause) {
    throw usageError(`cannot read bars ${file}: ${(cause as Error).message}`);
  }
  const ok =
    typeof doc.producer === "string" &&
    typeof doc.target === "string" &&
    typeof doc.level === "number" &&
    typeof doc.min_n === "number" &&
    Array.isArray(doc.horizons) &&
    doc.horizons.every(
      (h) =>
        h != null &&
        typeof h.horizon === "number" &&
        typeof h.spike_h === "number" &&
        isBound(h.vwe) &&
        isBound(h.coverage)
    );
  if (!ok) {
    throw usageError(
      `${file} is not a bars file`,
      "it needs producer, target, level, min_n and horizons[{horizon, spike_h, vwe: [lo, hi], coverage: [lo, hi]}]"
    );
  }
  return { backfill: false, ...doc } as Bars;
}

const f3 = (v: number | null | undefined): string => (v == null ? "n/a" : v.toFixed(3));
const within = (v: number | null, [lo, hi]: Bound): boolean => v != null && v >= lo && v <= hi;
const range = ([lo, hi]: Bound): string => `[${f3(lo)}, ${f3(hi)}]`;

function check(label: string, what: string, v: number | null, bound: Bound): Verdict {
  const pass = within(v, bound);
  return {
    pass,
    label,
    text: pass ? `${what} ${f3(v)} in ${range(bound)}` : `${what} ${f3(v)} outside ${range(bound)}`
  };
}

/** The three checks of one score row against its horizon's bars: n, vwe and coverage. */
function judgeRow(bars: Bars, bar: Bars["horizons"][number], s: ScoreRow, cov: CoverageRow[]) {
  const label = `h=${bar.spike_h} (horizon ${bar.horizon}) ${s.model_version}`;
  const level = cov.find((c) => Math.abs(c.level - bars.level) < 1e-9);
  const nOk = s.n >= bars.min_n;
  return [
    { pass: nOk, label, text: `n ${s.n} ${nOk ? ">=" : "<"} ${bars.min_n}` },
    check(label, "vwe", s.vwe, bar.vwe),
    check(label, "coverage", level?.coverage ?? null, bar.coverage)
  ];
}

/** Every bar judged: one verdict triple per matching score row, a FAIL for a horizon with none. */
export function judge(bars: Bars, scores: ScoreRow[], coverage: CoverageRow[]): Verdict[] {
  const mine = <T extends ScoreRow | CoverageRow>(rows: T[], horizon: number) =>
    rows.filter(
      (r) => r.producer === bars.producer && r.target === bars.target && r.horizon === horizon
    );
  return bars.horizons.flatMap((bar) => {
    const found = mine(scores, bar.horizon);
    if (found.length === 0) {
      return [
        {
          pass: false,
          label: `h=${bar.spike_h} (horizon ${bar.horizon})`,
          text: `no scores for ${bars.producer} ${bars.target}`
        }
      ];
    }
    return found.flatMap((s) =>
      judgeRow(
        bars,
        bar,
        s,
        mine(coverage, bar.horizon).filter((c) => c.model_version === s.model_version)
      )
    );
  });
}

function table(rows: string[][]): string {
  const widths = (rows[0] ?? []).map((_, i) => Math.max(...rows.map((r) => r[i]?.length ?? 0)));
  return rows
    .map((r) =>
      r
        .map((c, i) => c.padEnd(widths[i] ?? 0))
        .join("  ")
        .trimEnd()
    )
    .join("\n");
}

function coverageCell(rows: CoverageRow[]): string {
  if (rows.length === 0) return "n/a";
  return rows
    .map((c) => `${c.level}: ${f3(c.coverage)} [${f3(c.coverage_lo)}, ${f3(c.coverage_hi)}]`)
    .join("; ");
}

export function renderReport(scores: ScoreRow[], coverage: CoverageRow[]): string {
  if (scores.length === 0) return "no scores yet\n";
  const same = (s: ScoreRow) => (c: CoverageRow) =>
    c.target === s.target &&
    c.producer === s.producer &&
    c.model_version === s.model_version &&
    c.horizon === s.horizon;
  const rows = [
    [
      "TARGET",
      "PRODUCER",
      "MODEL",
      "HORIZON",
      "N",
      "VWE",
      "BIAS",
      "COVERAGE (level: value [95% bounds])"
    ],
    ...scores.map((s) => [
      s.target,
      s.producer,
      s.model_version,
      String(s.horizon),
      String(s.n),
      f3(s.vwe),
      f3(s.bias),
      coverageCell(coverage.filter(same(s)))
    ])
  ];
  return `${table(rows)}\n`;
}

function renderVerdicts(verdicts: Verdict[]): string {
  const lines = verdicts.map((v) => `${v.pass ? "PASS" : "FAIL"}  ${v.label}  ${v.text}`);
  return `\n${lines.join("\n")}\n`;
}

function query(opts: { backfill: boolean; bars?: Bars }): string {
  const q = new URLSearchParams();
  if (opts.backfill) q.set("backfill", "true");
  if (opts.bars) {
    q.set("producer", opts.bars.producer);
    q.set("target", opts.bars.target);
  }
  const s = q.toString();
  return s ? `?${s}` : "";
}

export async function runAirdynamicReport(
  ctx: Context,
  world: string,
  opts: { backfill?: boolean; bars?: string; json?: boolean }
): Promise<void> {
  const bars = opts.bars ? readBars(opts.bars, ctx.cwd) : undefined;
  const qs = query({ backfill: Boolean(opts.backfill) || Boolean(bars?.backfill), bars });
  const scores = await call<ScoreRow[]>(ctx, "GET", worldPath(ctx, world, `scores${qs}`));
  const coverage = await call<CoverageRow[]>(ctx, "GET", worldPath(ctx, world, `coverage${qs}`));
  const verdicts = bars ? judge(bars, scores, coverage) : [];
  const failed = verdicts.filter((v) => !v.pass);
  if (opts.json) {
    const doc = { scores, coverage, verdicts, passed: failed.length === 0 };
    process.stdout.write(`${JSON.stringify(doc, null, 2)}\n`);
  } else {
    process.stdout.write(renderReport(scores, coverage));
    if (bars) process.stdout.write(renderVerdicts(verdicts));
  }
  if (failed.length > 0) {
    throw new CliError(`${failed.length} of ${verdicts.length} bar checks failed`, {
      code: ExitCode.FAILURE
    });
  }
}

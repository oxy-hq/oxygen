/** What `oxyc compare` does; `compare-cli.ts` has its options. Loaded only when somebody runs it. */

import { resolve } from "node:path";
import { setTimeout } from "node:timers/promises";
import { openBrowser } from "../auth/login.js";
import { type Comparison, compareVersions, isUnchanged } from "../compare/compare.js";
import { writeReport } from "../compare/report.js";
import { reportData } from "../compare/report-data.js";
import { brokenLine } from "../compare/say.js";
import { terminalLines } from "../compare/terminal.js";
import { compareDir } from "../compare/versions.js";
import { endWithEverything } from "../local-app/serve.js";
import { out, terminalWidth } from "../ui/tty.js";
import { CliError, ExitCode } from "../util/errors.js";
import type { CompareFlags } from "./compare-cli.js";

/** `supplier-orders 1a2b3c4 to folder`: which app and which versions a report is about. */
const reportName = (dir: string, { before, after }: Comparison): string => {
  const called = (commit: string | null) => commit?.slice(0, 7) ?? "folder";
  return [dir.split("/").at(-1), called(before.commit), "to", called(after.commit)].join("-");
};

/** Ctrl-C ends a step, as git, before it is heard here. A moment later it ends this as well, and the step is not blamed. */
async function unlessEnded(cause: unknown): Promise<never> {
  await setTimeout(50);
  throw cause;
}

export async function runCompare(
  before: string | undefined,
  after: string | undefined,
  opts: CompareFlags
): Promise<void> {
  endWithEverything();
  const dir = resolve(opts.appDir ?? ".");
  const { comparison, walk } = await compareVersions({ dir, before, after }).catch(unlessEnded);
  // Said first: a folder that takes no file loses the report, and not what was found.
  if (!opts.json) {
    process.stdout.write(`${terminalLines(comparison, terminalWidth()).join("\n")}\n`);
  }
  const report = writeReport(
    reportData(comparison, walk),
    compareDir(dir),
    reportName(dir, comparison)
  );
  if (opts.json) {
    // Where each thing is on the page is for the report's pictures alone.
    const said = (key: string, value: unknown) => (key === "spots" ? undefined : value);
    process.stdout.write(`${JSON.stringify({ ...comparison, report }, said, 2)}\n`);
  } else {
    process.stdout.write(`${out.dim("report")}  ${report}\n`);
    // A page that says that nothing moved says no more than the line above.
    if (opts.open && !isUnchanged(comparison)) openBrowser(report);
  }
  if (comparison.broken.length === 0) return;
  throw new CliError(brokenLine(comparison.broken), { code: ExitCode.CHECK_FAILED });
}

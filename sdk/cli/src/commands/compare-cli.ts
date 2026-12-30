/** Wires `oxyc compare` onto the program: see old numbers beside new ones before shipping a change. */

import type { Command } from "commander";

export interface CompareFlags {
  appDir?: string;
  json?: boolean;
  open: boolean;
}

export function registerCompare(program: Command): void {
  program
    .command("compare")
    .description(
      "see old numbers beside new ones, on every screen, before shipping a change to an app"
    )
    .argument("[old]", "a commit, tag or branch (default: where this branch left origin/main)")
    .argument("[new]", "a commit, tag or branch (default: this folder as it is now)")
    .option("--app-dir <folder>", "the app's folder (default: this one)")
    .option("--json", "what differs, for a machine to read")
    .option("--no-open", "leave the report shut")
    .action(async (before: string | undefined, after: string | undefined, flags: CompareFlags) =>
      (await import("./compare.js")).runCompare(before, after, flags)
    );
}

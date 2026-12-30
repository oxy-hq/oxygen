/** Wires `oxyc model check` onto the program: which screens a change to the data model breaks. */

import type { Command } from "commander";

export interface ModelCheckFlags {
  appDir?: string;
  against: string;
  json?: boolean;
  open?: boolean;
}

export function registerModel(program: Command): void {
  const model = program.command("model").description("the workspace's data model");
  model
    .command("check")
    .description(
      "which app screens a change to the data model breaks, and which read a number it changes"
    )
    .option("--app-dir <folder>", "a folder of the repository (default: this one)")
    .option("--against <version>", "the version that is live", "origin/main")
    .option("--open", "open the picture: what changed, and the screens that read it")
    .option("--json", "the whole result as JSON")
    .action(async (flags: ModelCheckFlags) =>
      (await import("./model-check.js")).runModelCheck(flags)
    );
}

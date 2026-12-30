/**
 * `oxyc demo`: open the custom app in this folder on this machine, on made-up
 * data. No login, no deployment: its pages, its data model, its own functions
 * and tables all run here, and nothing they do leaves.
 */

import type { Command } from "commander";

const HELP = `
It is for looking and trying. Whether a version is ready to go live is checked on staging, not here:
the rows are made up, and nothing leaves this machine. After a change in the code, start it again.

Exit codes: 1 nothing could be pressed (--press); 2 a bad flag, or no app in the folder; 9 a screen
shows an error, stays empty or stands still (--shots), something does not work when it is pressed
(--press), or \`oxyc publish\` refuses the app (both).`;

export interface DemoFlags {
  appDir: string;
  open: boolean;
  build: boolean;
  shots?: string;
  press?: boolean;
  json?: boolean;
  port?: string;
  today?: string;
}

export function registerDemo(program: Command): void {
  program
    .command("demo")
    .description(
      "open a custom app on this machine on made-up data; its functions run, and Save saves"
    )
    .option("--app-dir <folder>", "the app's folder", ".")
    .option(
      "--shots <folder>",
      "save pictures of its screens (24 at most), desk and phone, and stop"
    )
    .option("--press", "press everything on every screen, say what does not work, and stop")
    .option("--json", "with --press: what it found, for a machine to read")
    .option("--today <date>", "make this day today, for the data and the pages: 2026-12-08")
    .option("--port <number>", "serve it on this port (default: a free one)")
    .option("--no-open", "do not open the browser")
    .option("--no-build", "use the pages built before")
    .addHelpText("after", HELP)
    .action(async (flags: DemoFlags) => (await import("./demo.js")).runDemo(flags));
}

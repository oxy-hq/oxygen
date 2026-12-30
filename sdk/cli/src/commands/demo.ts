/** What `oxyc demo` does; `demo-cli.ts` has its options. Loaded only when somebody runs it. */

import { statSync } from "node:fs";
import { join, resolve } from "node:path";
import { openBrowser } from "../auth/login.js";
import { instantOn, moveClock } from "../demo/clock.js";
import { type Demo, openDemo } from "../demo/open.js";
import { pressAll } from "../demo/press/index.js";
import { pressLines, refusedByPublish } from "../demo/press/say.js";
import {
  gistOf,
  NOT_TOLD_APART,
  notOpened,
  onceInFull,
  screenLines,
  whatIsBehind,
  whatIsMissing
} from "../demo/say.js";
import { takePictures } from "../demo/shots.js";
import { besides, faultIn, firstLine, type Heard } from "../demo/troubles.js";
import type { LocalApp } from "../local-app/app.js";
import { appIn } from "../local-app/build.js";
import { endWithEverything, untilEnded } from "../local-app/serve.js";
import * as log from "../ui/log.js";
import { err, out } from "../ui/tty.js";
import { CliError, ExitCode, usageError } from "../util/errors.js";
import { oxycCacheDir } from "../util/paths.js";
import type { DemoFlags } from "./demo-cli.js";

function portIn(text: string | undefined): number | undefined {
  if (text === undefined) return undefined;
  const port = Number(text);
  if (Number.isInteger(port) && port > 0 && port < 65_536) return port;
  throw usageError(`\`${text}\` is not a port`, "leave --port away to get a free one");
}

/** A function may log a line for every row it reads. */
const MOST_LOGGED = 5;

/** Tells what a function logs, of a failed call, and of what a good one would have sent, as it happens. */
function teller(): (heard: Heard) => void {
  const said = new Set<string>();
  return (heard) => {
    for (const line of heard.run?.logs.slice(0, MOST_LOGGED) ?? [])
      log.say(`  ${err.dim(`${heard.call.name}: ${firstLine(line)}`)}`);
    const fault = faultIn(heard);
    if (fault) log.say(`  ${err.red("✗")} ${onceInFull(fault, said)}`);
    for (const line of besides(heard))
      log.say(`  ${err.dim("·")} ${onceInFull(line, said, gistOf(line))}`);
  };
}

const NO_PORT: Record<string, string> = { EADDRINUSE: "is taken", EACCES: "may not be used here" };

/** Serve the app until the person ends it. */
async function show(demo: Demo, { port, open }: { port?: number; open: boolean }): Promise<void> {
  const { app, sample } = demo;
  const until = untilEnded();
  const { url } = await demo
    .serve({ port, hear: teller() })
    .catch((cause: NodeJS.ErrnoException) => {
      const why = NO_PORT[cause.code ?? ""];
      if (!why) throw cause;
      throw usageError(`port ${port} ${why}`, "leave --port away to get a free one");
    });
  process.stdout.write(`${out.bold(app.name)} is open on made-up data   ${url}\n`);
  log.say(`  ${whatIsBehind(app, sample)}`);
  for (const line of whatIsMissing(sample.gaps())) log.say(`  ${err.yellow(line)}`);
  log.say(`  ${NOT_TOLD_APART}`);
  log.say("  nothing leaves this machine. Ctrl-C closes it.");
  if (open) openBrowser(url);
  await until;
}

const notWell = (what: string) => new CliError(what, { code: ExitCode.CHECK_FAILED });

/** Save a picture of every screen, and say which ones are broken. */
async function picture(demo: Demo, folder: string): Promise<void> {
  endWithEverything();
  process.stdout.write(`${out.bold(demo.app.name)} on made-up data, the screens it links to\n`);
  const said = new Set<string>();
  const pictures = await takePictures(demo, folder, (screen) => {
    process.stdout.write(`${screenLines(screen, said).join("\n")}\n`);
  });
  const { screens, distinct, alike } = pictures;
  for (const line of notOpened(pictures)) process.stdout.write(`  ${line}\n`);
  for (const line of whatIsMissing(demo.sample.gaps())) log.say(`  ${err.yellow(line)}`);
  const more = alike ? `, and ${alike} that show the same as one of them` : "";
  process.stdout.write(`${distinct} pictures, desk and phone, in ${folder}${more}\n`);
  log.say(`  ${NOT_TOLD_APART}`);
  const broken = screens.filter(({ problems }) => problems.size > 0).length;
  if (broken > 0) throw notWell(`${broken} of ${screens.length} screens did not open well`);
}

/** Press everything in the app, and say what does not work. */
async function press(app: LocalApp, open: () => Promise<Demo>, isJson = false): Promise<void> {
  endWithEverything();
  const pressed = await pressAll(open, join(oxycCacheDir(), "press", `${app.orgSlug}-${app.slug}`));
  const said = isJson ? JSON.stringify(pressed, null, 2) : pressLines(app.name, pressed).join("\n");
  process.stdout.write(`${said}\n`);
  for (const line of whatIsMissing(pressed.gaps)) log.say(`  ${err.yellow(line)}`);
  if (pressed.faults.length > 0) throw notWell("not everything works");
  if (pressed.isKnown) return;
  throw new CliError("whether it works is not known", { code: ExitCode.FAILURE });
}

/** Where the pictures go, and whether they can. */
function folderIn({ shots, press: isPressing }: DemoFlags): string | undefined {
  if (shots === undefined) return undefined;
  if (isPressing)
    throw usageError("--shots and --press are two runs", "give one of them at a time");
  const folder = resolve(shots);
  if (statSync(folder, { throwIfNoEntry: false })?.isDirectory() ?? true) return folder;
  throw usageError(`\`${shots}\` is a file`, "--shots takes the folder for the pictures");
}

export async function runDemo(flags: DemoFlags): Promise<void> {
  const port = portIn(flags.port);
  const folder = folderIn(flags);
  if (flags.json && !flags.press) throw usageError("--json goes with --press", "add --press");
  const now = flags.today === undefined ? undefined : instantOn(flags.today);
  const app = appIn(resolve(flags.appDir), flags.build);
  if (now !== undefined) moveClock(now);
  const open = () => openDemo(app, { now });
  if (flags.press) return press(app, open, flags.json);
  const refused = refusedByPublish(app);
  for (const { what } of refused) log.say(`  ${err.red("✗")} \`oxyc publish\` refuses it: ${what}`);
  const demo = await open();
  try {
    if (folder === undefined) await show(demo, { port, open: flags.open });
    else await picture(demo, folder);
  } finally {
    await demo.close();
  }
  if (folder !== undefined && refused.length > 0) throw notWell("`oxyc publish` refuses it");
}

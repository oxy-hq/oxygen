/** What `oxyc first-user` does; `first-user-cli.ts` has its options. Loaded only when somebody runs it. */

import { openBrowser } from "../auth/login.js";
import { instantOn, moveClock } from "../demo/clock.js";
import { asJson } from "../first-user/as-json.js";
import { requireClaude } from "../first-user/claude.js";
import { type FirstUse, firstUse } from "../first-user/first-user.js";
import { jobFor, keepJob, takesFiles } from "../first-user/job.js";
import { priced, summaryOf, WHAT_IS_REAL, whatItTakes } from "../first-user/say.js";
import { localApp } from "../local-app/app.js";
import { appIn } from "../local-app/build.js";
import { endWithEverything } from "../local-app/serve.js";
import * as log from "../ui/log.js";
import { wrap } from "../ui/render.js";
import { stdoutIsTty } from "../ui/tty.js";
import type { FirstUserFlags } from "./first-user-cli.js";

function costOf({ seconds, usd }: FirstUse): string {
  const time = `${Math.floor(seconds / 60)} min ${seconds % 60} s`;
  return `${time} of your own Claude, ${priced(usd)}. Made-up rows, and an AI, not your customer.`;
}

export async function runFirstUser(opts: FirstUserFlags): Promise<void> {
  const { model, json, screen } = opts;
  const runs = Number(opts.runs);
  const now = opts.today === undefined ? undefined : instantOn(opts.today);
  const { dir, name } = localApp(opts.appDir);
  requireClaude();
  const job = jobFor(dir, opts.job);

  endWithEverything();
  const app = appIn(dir, opts.build);
  // Only now: a call that is wrong leaves nothing behind.
  keepJob(job);
  log.say(`An AI is using ${name} for the first time. It sees only the screen.`);
  for (const line of wrap(WHAT_IS_REAL)) log.say(line);
  log.say(`  takes ${whatItTakes(runs)}`);
  for (const line of wrap(`its job: ${job.text}`)) log.info(`  ${line}`);
  if (job.keepIn) log.info(`  kept in ${job.keepIn}, so the next time needs no --job`);
  if (takesFiles(app))
    log.info("  it has no file to give: an import or a photo is out of its reach");
  // The rows, the app's functions and its pages all ask this process what day it is.
  if (now !== undefined) moveClock(now);
  const use = await firstUse({ app, now, job: job.text, runs, screen, model });
  if (json) {
    process.stdout.write(`${asJson(use)}\n`);
    return;
  }
  process.stdout.write(`${summaryOf(use)}\n`);
  log.info(costOf(use));
  if (opts.open && stdoutIsTty()) openBrowser(`${use.dir}/index.html`);
}

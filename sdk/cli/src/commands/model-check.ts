/** What `oxyc model check` does; `model-check-cli.ts` has its options. Loaded only when somebody runs it. */

import { resolve } from "node:path";
import { openBrowser } from "../auth/login.js";
import { breaksSomething, checkModel } from "../model-check/check/check-model.js";
import { pictureOf } from "../model-check/picture/draw.js";
import { writePicture } from "../model-check/picture/page.js";
import type { PictureData } from "../model-check/picture/shape.js";
import { reportOf } from "../model-check/report/report.js";
import { out } from "../ui/tty.js";
import { CliError, ExitCode } from "../util/errors.js";
import { repoRoot } from "../util/git.js";
import type { ModelCheckFlags } from "./model-check-cli.js";

function show(picture: PictureData, top: string, json = false): void {
  // A picture of nothing says no more than the lines above.
  if (picture.views.length === 0) return;
  const file = writePicture(picture, top);
  if (!json) process.stdout.write(`${out.dim("picture")}  ${file}\n`);
  openBrowser(file);
}

export async function runModelCheck({
  appDir = ".",
  against,
  json,
  open
}: ModelCheckFlags): Promise<void> {
  const folder = resolve(appDir);
  const top = repoRoot(folder);
  if (!top) {
    throw new CliError(`${folder} is not in a git repository`, {
      code: ExitCode.USAGE,
      hint: "the check compares this folder with an older version of itself"
    });
  }
  const check = await checkModel(top, against);
  process.stdout.write(`${json ? JSON.stringify(check, null, 2) : reportOf(check)}\n`);
  if (open) show(pictureOf(check), top, json);
  if (breaksSomething(check)) process.exitCode = ExitCode.CHECK_FAILED;
}

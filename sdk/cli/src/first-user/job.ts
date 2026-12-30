/**
 * The job the AI is given: one or two plain sentences about what the customer
 * has to get done, kept beside the app so that nobody types them twice.
 */

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { LocalApp } from "../local-app/app.js";
import { filesUnder } from "../sample-data/data-model.js";
import { usageError } from "../util/errors.js";

/** Beside `oxy-app.json`. */
const JOB_FILE = "first-user.md";

const EXAMPLE =
  '--job "You buy the stock for a shop. Decide what to order this week, from whom, and how many."';

export interface Job {
  text: string;
  /** The file to keep it in for the next time, when none is kept yet. */
  keepIn?: string;
}

/** The job in `given`, or the one kept in the app's folder. */
export function jobFor(dir: string, given = ""): Job {
  const file = join(dir, JOB_FILE);
  const kept = existsSync(file) ? readFileSync(file, "utf8").trim() : "";
  const text = given.trim() || kept;
  if (text === "") {
    throw usageError("what is the customer's job? Say it in one or two sentences", EXAMPLE);
  }
  return kept === "" ? { text, keepIn: file } : { text };
}

export function keepJob({ text, keepIn }: Job): void {
  if (keepIn) writeFileSync(keepIn, `${text}\n`);
}

/** A place to pick a file in, as a page's code has it. */
const PICKS_FILE = /\btype\s*[:=]\s*["'`]file["'`]/;

/** Whether `app` takes files from the person's machine. The AI has none there. */
export const takesFiles = ({ built }: LocalApp): boolean =>
  filesUnder(built, /\.(?:html|m?js)$/, /^$/).some((page) =>
    PICKS_FILE.test(readFileSync(page, "utf8"))
  );

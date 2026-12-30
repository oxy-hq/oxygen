/**
 * The commands that look after a custom app on this machine: open it on made-up
 * data, put two versions side by side, have an AI use it first, and find the
 * screens a change to the data model breaks. They take no `--env` and no token:
 * there is nobody to sign in to.
 */

import type { Command } from "commander";
import { registerCompare } from "./compare-cli.js";
import { registerDemo } from "./demo-cli.js";
import { registerFirstUser } from "./first-user-cli.js";
import { registerModel } from "./model-check-cli.js";

export function registerAppCare(program: Command): void {
  registerDemo(program);
  registerCompare(program);
  registerFirstUser(program);
  registerModel(program);
}

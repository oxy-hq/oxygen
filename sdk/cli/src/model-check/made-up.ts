/**
 * Repositories made up for the tests of this folder: the corner shop
 * (`fixtures/corner-shop`), and what a test writes into it.
 */

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { CORNER_SHOP } from "../testing/corner-shop.js";
import { checkVersions, type ModelCheck } from "./check/check-model.js";
import { Engine } from "./model/engine.js";
import type { SourceFiles } from "./run/resolve.js";

/** A whole new text, a change to the one that is there, or `undefined`: the file is taken away. */
export type Written = string | undefined | ((text: string) => string);
export type Changes = Record<string, Written>;

type Texts = Record<string, string>;

/** A repository that is nowhere but in memory. */
export function filesFrom(texts: Texts): SourceFiles {
  const paths = Object.keys(texts).sort();
  return {
    has: (path) => Object.hasOwn(texts, path),
    read: (path) => (Object.hasOwn(texts, path) ? texts[path] : undefined),
    paths: () => paths
  };
}

function changed(texts: Texts, changes: Changes): Texts {
  const all = { ...texts };
  for (const [path, change] of Object.entries(changes)) {
    const text = typeof change === "function" ? change(all[path] ?? "") : change;
    if (text === undefined) delete all[path];
    else all[path] = text;
  }
  return all;
}

let shop: Texts | undefined;

function shopTexts(): Texts {
  shop ??= Object.fromEntries(
    readdirSync(CORNER_SHOP, { recursive: true, encoding: "utf8" })
      .map((name) => join(CORNER_SHOP, name))
      .filter((path) => statSync(path).isFile())
      .map((path) => [relative(CORNER_SHOP, path).split(sep).join("/"), readFileSync(path, "utf8")])
  );
  return shop;
}

/** The corner shop with `changes` made to it, one after the other. */
export const shopWith = (...changes: Changes[]): SourceFiles =>
  filesFrom(changes.reduce(changed, shopTexts()));

/** Puts `to` where `from` is. It must be there: a test that changes nothing proves nothing. */
export const instead =
  (from: string, to: string) =>
  (text: string): string => {
    if (!text.includes(from)) throw new Error(`the made-up file has no \`${from}\``);
    return text.replace(from, () => to);
  };

/** Changes one after the other. */
export const both =
  (...steps: ((text: string) => string)[]) =>
  (text: string): string =>
    steps.reduce((now, step) => step(now), text);

/** The line of a file of the shop that `words` stand on. */
export function lineOf(files: SourceFiles, path: string, words: string): number {
  const text = files.read(path) ?? "";
  if (!text.includes(words)) throw new Error(`${path} has no \`${words}\``);
  return text.slice(0, text.indexOf(words)).split("\n").length;
}

let engine: Promise<Engine> | undefined;

/** The platform's own engine: one for all the tests of a file. */
export const theEngine = (): Promise<Engine> => {
  engine ??= Engine.start();
  return engine;
};

/** What `change` does to the shop, when the live one is the shop with `live` in it. */
export async function checkOf(change: Changes, live: Changes = {}): Promise<ModelCheck> {
  const files = { now: shopWith(live, change), live: shopWith(live), touched: Object.keys(change) };
  const checked = checkVersions(files, await theEngine());
  const how = { against: "origin/main", start: "a1b2c3", behind: 0, clashes: [], seconds: 0.1 };
  return { ...how, ...checked };
}

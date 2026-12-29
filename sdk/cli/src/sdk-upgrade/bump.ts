/**
 * The one line an SDK upgrade changes by hand: `"@oxy-hq/sdk": "^2.36.0"`.
 *
 * TEXT, NOT `JSON.stringify`. Rewriting the parsed object would reformat a
 * file this command has no business touching beyond one value.
 */

import { SDK_PACKAGE, versionFloor } from "../publish/versions.js";

const ENTRY = new RegExp(`("${SDK_PACKAGE}"\\s*:\\s*")([^"]*)(")`, "g");
/** A range this command can move: exact, `^` or `~`, and nothing else. */
const MOVABLE = /^[\^~]?\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;
const EXACT = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;

export function isExactVersion(version: string): boolean {
  return EXACT.test(version);
}

export type SdkSpec =
  /** The app does not name the SDK. */
  | { kind: "none" }
  /** It names it in a form with no version to move (`catalog:`, `workspace:*`, a URL). */
  | { kind: "unmovable"; spec: string }
  | { kind: "range"; spec: string };

/** How a `package.json` names the SDK. The first entry answers for the file. */
export function sdkSpec(packageJson: string): SdkSpec {
  const spec = [...packageJson.matchAll(ENTRY)][0]?.[2];
  if (spec === undefined) return { kind: "none" };
  return MOVABLE.test(spec) ? { kind: "range", spec } : { kind: "unmovable", spec };
}

export const operatorOf = (spec: string): string => /^[\^~]?/.exec(spec)?.[0] ?? "";

interface BumpOptions {
  /** Leave the operator out, for the install that has to land on this version. */
  exact?: boolean;
  /** What goes back where there is none: a run that was stopped left the exact version behind. */
  operator?: string;
}

/** `^2.36.0` → `^2.39.0`: the version moves, the range operator stays. */
export function bump(packageJson: string, version: string, opts: BumpOptions = {}): string {
  return packageJson.replace(ENTRY, (whole, head: string, spec: string, tail: string) => {
    if (!MOVABLE.test(spec)) return whole;
    const operator = opts.exact ? "" : operatorOf(spec) || (opts.operator ?? "");
    return `${head}${operator}${version}${tail}`;
  });
}

/** Is `spec` already at `version`, or past it? This command never downgrades. */
export function reaches(spec: string, version: string): boolean {
  const have = versionFloor(spec);
  const want = versionFloor(version);
  if (!have || !want) return false;
  for (const i of [0, 1, 2] as const) {
    if (have[i] !== want[i]) return have[i] > want[i];
  }
  return true;
}

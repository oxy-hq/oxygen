/**
 * An app's pages, built here: as its folder is now, or as it was at a commit.
 *
 * The version at a commit is built in a folder of its own, from what git holds
 * and with the packages its lockfile names. Nothing in the person's checkout is
 * touched: no branch is changed and no file written.
 *
 * A BUILD RUNS WHAT THE REPOSITORY SAYS, as the person at the keyboard. It is
 * handed no token and no login ({@link buildEnv}), so nothing it starts can use
 * one by accident.
 */

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { devNull } from "node:os";
import { basename, dirname, join, relative } from "node:path";
import { askGit, namesIn } from "../model-check/repository.js";
import { buildSteps } from "../publish/manifest.js";
import * as log from "../ui/log.js";
import { CliError, ExitCode, usageError } from "../util/errors.js";
import { repoRoot } from "../util/git.js";
import { ensureDir } from "../util/paths.js";
import { type LocalApp, localApp } from "./app.js";

const SECRET =
  /^OXYC?_|(?:TOKEN|SECRET|PASSWORD|CREDENTIALS?|(?:API|ACCESS|SECRET|PRIVATE)_?KEY(?:_ID)?)$/i;
/** An install may need these for a private registry. */
const REGISTRY = /^(?:npm|node_auth)_/i;
/** A bundler writes these into the page's script for everybody. Without them it is another script. */
const SHOWN = /^(?:VITE|(?:NEXT_)?PUBLIC)_/;

/** This process's environment without anything that signs in somewhere. */
export function buildEnv(app: LocalApp, env: NodeJS.ProcessEnv = process.env): NodeJS.ProcessEnv {
  const isKept = (name: string) => !SECRET.test(name) || REGISTRY.test(name) || SHOWN.test(name);
  const kept = Object.entries(env).filter(([name]) => isKept(name));
  return {
    ...Object.fromEntries(kept),
    CI: "1",
    // pnpm 11 and later end an install at a package whose install script the
    // repository never decided on. An earlier version could not know that rule.
    pnpm_config_strict_dep_builds: "false",
    OXY_CREDENTIALS_PATH: devNull,
    OXY_APP_BASE_PATH: app.basePath
  };
}

/** How much of a failed step's output is quoted. */
const QUOTED_LINES = 12;
/** What a shell answers for a program that was stopped with Ctrl-C. */
const INTERRUPTED = 130;

function run(label: string, command: string, cwd: string, env: NodeJS.ProcessEnv): void {
  const doing = log.step(`${label}: ${command}`);
  const result = spawnSync("sh", ["-c", command], {
    cwd,
    env,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024
  });
  if (!result.error && result.status === 0) {
    doing.done();
    return;
  }
  doing.done("failed");
  // Ctrl-C ends the step, and nothing here hears of it before the step has ended.
  if (result.signal === "SIGINT" || result.status === INTERRUPTED) process.exit(INTERRUPTED);
  const said = `${result.stdout ?? ""}\n${result.stderr ?? ""}`.trim().split("\n");
  throw new CliError(`${label} failed: \`${command}\` in ${cwd}`, {
    code: ExitCode.FAILURE,
    detail: result.error?.message ?? said.slice(-QUOTED_LINES).join("\n")
  });
}

function pagesOf(app: LocalApp): LocalApp {
  if (existsSync(join(app.built, "index.html"))) return app;
  throw new CliError(`the build of ${app.name} left no index.html in ${app.built}`, {
    code: ExitCode.FAILURE,
    hint: "oxy-app.json `build.outDir` names the folder the build writes to"
  });
}

/** Build the app in `dir` as it is now. Its packages must be installed. */
export function buildHere(dir: string): LocalApp {
  const app = localApp(dir);
  run("build", buildSteps(app.manifest).command, app.dir, buildEnv(app));
  return pagesOf(app);
}

/** The app in `dir`, with its pages built now or, when the person says so, before (`--no-build`). */
export function appIn(dir: string, build: boolean): LocalApp {
  if (build) return buildHere(dir);
  const app = localApp(dir);
  if (existsSync(join(app.built, "index.html"))) return app;
  throw usageError(`${app.name} has no built pages in ${app.built}`, "leave --no-build away");
}

/** The commit `ref` names, in full. */
export function commitOf(dir: string, ref: string): string {
  const root = repoRoot(dir);
  if (!root) throw usageError(`${dir} is not in a git repository, so it has no earlier version`);
  const found = askGit(root, ["rev-parse", "--verify", "--quiet", `${ref}^{commit}`]);
  if (!found) throw usageError(`${root} has no commit \`${ref}\``);
  return found.toString().trim();
}

/** A link that leads nowhere is none: a bundler passes over it as well. */
const isFile = (path: string): boolean => existsSync(path) && statSync(path).isFile();

/** What a build of `dir` reads and git ignores: the `.env*` files beside the app and at the root, each with its text. */
function ownSettings(dir: string): Array<[file: string, text: string]> {
  const root = repoRoot(dir) ?? dirname(dir);
  const places = ["", relative(root, realpathSync(dir))].map((at) => `:(glob)${join(at, ".env*")}`);
  const ignored = ["ls-files", "-z", "--others", "--ignored", "--exclude-standard", ...places];
  return namesIn(askGit(root, ignored) ?? Buffer.of())
    .filter((file) => basename(file).startsWith(".env") && isFile(join(root, file)))
    .map((file) => [file, readFileSync(join(root, file), "utf8")]);
}

/** What an old version is kept under. With settings that git does not hold it is another one; only a sum tells of them. */
export function keptAs(dir: string, sha: string, env: NodeJS.ProcessEnv = process.env): string {
  const shell = Object.keys(env).filter((name) => SHOWN.test(name));
  const settings = [...ownSettings(dir), ...shell.sort().map((name) => [name, env[name]])];
  const sum = createHash("sha256").update(JSON.stringify(settings)).digest("hex");
  return settings.length === 0 ? sha : `${sha}-${sum.slice(0, 12)}`;
}

/** The whole repository at `sha`, as files only. Once: another of its apps may be open from there. */
function unpack(root: string, sha: string, into: string): void {
  const whole = join(into, ".oxyc-unpacked");
  if (existsSync(whole)) return;
  const packed = join(into, ".source.tar");
  const read = spawnSync("git", ["archive", "-o", packed, sha], { cwd: root, encoding: "utf8" });
  const laid = read.status === 0 ? spawnSync("tar", ["-xf", packed, "-C", into]) : undefined;
  rmSync(packed, { force: true });
  if (laid?.status !== 0) {
    throw new CliError(`could not read ${sha.slice(0, 7)} out of ${root}`, {
      code: ExitCode.FAILURE,
      detail: (read.stderr || String(laid?.stderr ?? "")).trim()
    });
  }
  writeFileSync(whole, "");
}

export const isRunning = (pid: number): boolean => {
  try {
    return process.kill(pid, 0);
  } catch (cause) {
    return (cause as NodeJS.ErrnoException).code === "EPERM";
  }
};

const WAIT_MS = 300;

/** `false` as long as another `oxyc` has it. What one that was stopped, or that found the disk full, left does not count. */
function take(mark: string): boolean {
  try {
    writeFileSync(mark, String(process.pid), { flag: "wx" });
    return true;
  } catch (cause) {
    if ((cause as NodeJS.ErrnoException).code !== "EEXIST") throw cause;
    if (!existsSync(mark)) return false;
    const [pid, age] = [Number(readFileSync(mark, "utf8")), Date.now() - statSync(mark).mtimeMs];
    // This very moment it may not have its number yet, and no build takes a quarter of an hour.
    const isLeft = pid === 0 ? age > WAIT_MS : pid === process.pid || !isRunning(pid);
    if (isLeft || age > 15 * 60_000) rmSync(mark, { force: true });
    return false;
  }
}

/** Does `work` with `folder` to itself: two runs may need the same version at the same moment. */
function alone<T>(folder: string, work: () => T): T {
  const mark = join(ensureDir(folder), ".oxyc-building");
  for (let times = 0; !take(mark); times += 1) {
    if (times === 1) log.info(`another oxyc builds the same version: waiting for ${mark} to go`);
    // In a program of its own: Ctrl-C ends that, and nothing in here hears of it before the wait is over.
    if (spawnSync("sleep", [`${WAIT_MS / 1000}`]).signal) process.exit(INTERRUPTED);
  }
  try {
    return work();
  } finally {
    rmSync(mark, { force: true });
  }
}

/**
 * The app in `dir` as it was at `sha`, built in `into`, beside other apps of
 * that version. One that is already there is used again: a commit does not
 * change.
 */
export function buildAt(dir: string, sha: string, into: string): LocalApp {
  const root = repoRoot(dir) ?? dirname(dir);
  const place = join(into, relative(root, realpathSync(dir)));
  // Pages alone do not say that it is built: a step after them may have failed, and git may hold some.
  const whole = join(place, ".oxyc-built");
  const built = () => (existsSync(whole) ? localApp(place, into) : undefined);
  const build = (): LocalApp => {
    unpack(root, sha, into);
    if (!existsSync(join(place, "oxy-app.json"))) {
      throw usageError(`${relative(root, dir) || dir} was not an app at ${sha.slice(0, 7)}`);
    }
    for (const [file, text] of ownSettings(dir)) writeFileSync(join(into, file), text);
    const app = localApp(place, into);
    const steps = buildSteps(app.manifest);
    run("install", steps.install, app.dir, buildEnv(app));
    run("build", steps.command, app.dir, buildEnv(app));
    pagesOf(app);
    writeFileSync(whole, "");
    return app;
  };
  return built() ?? alone(into, () => built() ?? build());
}

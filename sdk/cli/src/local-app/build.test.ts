import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  symlinkSync,
  utimesSync,
  writeFileSync
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { copyOfShop } from "../testing/corner-shop.js";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { localApp } from "./app.js";
import { buildAt, buildEnv, buildHere, commitOf, keptAs } from "./build.js";

vi.setConfig(BUSY_MACHINE);
process.env.OXYC_QUIET = "1";

const COVER = "export const COVER_DAYS = ";
let dir: string;
let root: string;
const rule = () => join(dir, "page", "rule.js");
const git = (...args: string[]) =>
  execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.com", ...args], {
    cwd: root,
    encoding: "utf8"
  }).trim();

beforeAll(() => {
  dir = copyOfShop();
  root = dirname(dirname(dir));
  writeFileSync(join(dir, "build.mjs"), "\nif (process.env.STOP) process.exit(1);", { flag: "a" });
  writeFileSync(join(root, ".gitignore"), ".env*");
  writeFileSync(join(dir, ".env.local"), "VITE_COVER=45");
  git("init", "--quiet", "--initial-branch=main");
  git("add", ".");
  git("commit", "--quiet", "-m", "first");
  writeFileSync(rule(), readFileSync(rule(), "utf8").replace(`${COVER}30`, `${COVER}45`));
});

describe("an app built here", () => {
  it("is the folder as it is now, with what is not committed", () => {
    const app = buildHere(dir);
    expect(readFileSync(join(app.built, "rule.js"), "utf8")).toContain(`${COVER}45`);
  });

  it("is built with no way to sign in anywhere, and with what a bundler shows everybody anyway", () => {
    const all = ["API_KEY", "OXY_TOKEN", "VITE_API_KEY", "NEXT_PUBLIC_TOKEN", "PUBLIC_API_KEY"];
    const env = buildEnv(localApp(dir), Object.fromEntries(all.map((name) => [name, "k"])));
    expect(all.filter((name) => name in env)).toEqual(all.slice(2));
  });

  it("is an earlier version in a folder of its own, and the checkout stays as it was", () => {
    const before = git("status", "--porcelain");
    const into = mkdtempSync(join(tmpdir(), "earlier-"));
    const app = buildAt(dir, commitOf(dir, "HEAD"), into);
    expect(readFileSync(join(app.built, "rule.js"), "utf8")).toContain(`${COVER}30`);
    expect(app.dir.startsWith(into)).toBe(true);
    expect(readFileSync(join(app.dir, ".env.local"), "utf8")).toBe("VITE_COVER=45");
    expect(app.workspace).toBeDefined();
    expect(git("status", "--porcelain")).toBe(before);
  });

  it("is another version with other settings that git does not hold, in a file or in the shell", () => {
    const shells = [{}, { VITE_COVER: "60" }, { PUBLIC_COVER: "60" }];
    const names = shells.map((shell) => keptAs(dir, "1a2b3c4", shell));
    writeFileSync(join(root, ".env"), "VITE_COVER=60");
    names.push(keptAs(dir, "1a2b3c4", {}), keptAs(copyOfShop(), "1a2b3c4", {}));
    expect([names[4], new Set(names).size]).toEqual(["1a2b3c4", 5]);
    // A link that leads nowhere and a folder set nothing.
    symlinkSync("no-such-settings", join(dir, ".env.production"));
    git("init", "--quiet", join(dir, ".envs"));
    expect(keptAs(dir, "1a2b3c4", {})).toBe(names[3]);
  });

  it("is built once, but again when a step after its pages failed", () => {
    const into = mkdtempSync(join(tmpdir(), "earlier-"));
    const build = () => join(buildAt(dir, commitOf(dir, "HEAD"), into).built, "index.html");
    vi.stubEnv("STOP", "1");
    for (const _ of ["first", "second"]) expect(build).toThrow(/build failed/);
    vi.unstubAllEnvs();
    writeFileSync(build(), "kept");
    expect(readFileSync(build(), "utf8")).toBe("kept");
  });

  it.each(["", process.pid, 1])("does not wait for a mark that was left with “%s” in it", (run) => {
    const mark = join(mkdtempSync(join(tmpdir(), "earlier-")), ".oxyc-building");
    writeFileSync(mark, `${run}`);
    utimesSync(mark, 1, run === 1 ? 1 : Date.now() / 1000 - 1);
    expect(buildAt(dir, commitOf(dir, "HEAD"), dirname(mark)).dir).toContain(dirname(mark));
  });

  it("waits for another run that builds in the same version, and takes what it left", () => {
    const into = mkdtempSync(join(tmpdir(), "earlier-"));
    const last = join(into, "last.txt");
    const other = `(sleep 1; touch ${last}) >/dev/null 2>&1 & echo $!`;
    writeFileSync(join(into, ".oxyc-building"), execFileSync("sh", ["-c", other]));
    buildAt(dir, commitOf(dir, "HEAD"), into);
    expect(existsSync(last)).toBe(true);
    expect(existsSync(join(into, ".oxyc-building"))).toBe(false);
  });

  it("says which commit there is none of", () => {
    expect(() => commitOf(dir, "no-such-branch")).toThrow(/no commit `no-such-branch`/);
  });

  it("quotes a build that fails", () => {
    const broken = copyOfShop();
    writeFileSync(join(broken, "build.mjs"), 'throw new Error("no such colour");');
    expect(() => buildHere(broken)).toThrow(
      expect.objectContaining({ detail: expect.stringContaining("no such colour") })
    );
  });

  it("ends as Ctrl-C ends any program when somebody stops it", () => {
    const stopped = copyOfShop();
    writeFileSync(join(stopped, "build.mjs"), 'process.kill(process.pid, "SIGINT");');
    const left = vi.spyOn(process, "exit").mockImplementation((code) => {
      throw new Error(`left with ${code}`);
    });
    expect(() => buildHere(stopped)).toThrow("left with 130");
    left.mockRestore();
  });
});

import { execSync, spawnSync } from "node:child_process";
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  renameSync,
  writeFileSync
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { buildHere } from "../local-app/build.js";
import { copyOfShop } from "../testing/corner-shop.js";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { builtVersion, versionsOf } from "./versions.js";

vi.setConfig(BUSY_MACHINE);

describe("which versions are meant", () => {
  let dir: string;
  let first: string;
  let left: string;
  let now: string;

  beforeAll(() => {
    dir = realpathSync(mkdtempSync(join(tmpdir(), "oxyc-versions-")));
    const git = (...args: string[]) => {
      const who = ["-c", "user.name=Test", "-c", "user.email=test@example.com"];
      return spawnSync("git", [...who, ...args], { cwd: dir, encoding: "utf8" }).stdout.trim();
    };
    const commit = (file: string) => {
      writeFileSync(join(dir, file), "{}");
      git("add", ".");
      git("commit", "-qm", file);
      return git("rev-parse", "HEAD");
    };
    git("init", "-qb", "main");
    first = commit("notes.txt");
    left = commit("oxy-app.json");
    git("tag", "v1");
    git("checkout", "-qb", "new-rule");
    now = commit("rule.ts");
  });

  it("compares the folder with where its branch left the main one", () => {
    expect(versionsOf(dir)).toEqual({
      before: { name: `main (${left.slice(0, 7)})`, commit: left },
      after: { name: "what is in this folder", commit: null }
    });
  });

  it("takes a tag, a branch and a commit, and says which commit each is", () => {
    const { before, after } = versionsOf(dir, "v1", now.slice(0, 10));
    expect(before.name).toBe(`v1 (${left.slice(0, 7)})`);
    expect(after.name).toBe(now.slice(0, 7));
  });

  it("keeps an old version while another run reads it, and else the three used last", () => {
    const [cwd, ended] = [copyOfShop(), 2 ** 22 + 1];
    const who = "-c user.name=Test -c user.email=test@example.com";
    execSync("git init -q ../.. && git add ../..", { cwd });
    const versions = [process.ppid, ended, ended, ended, ended].map((run) => {
      execSync(`git ${who} commit -q --allow-empty -m more`, { cwd });
      const { dir: built } = builtVersion(cwd, versionsOf(cwd, "HEAD").before);
      const mark = join(built, "../../.oxyc-read-by-");
      renameSync(mark + process.pid, mark + run);
      return built;
    });
    expect(versions.map((built) => existsSync(built))).toEqual([true, false, true, true, true]);
  });

  it("serves the folder as it is now from a copy, which goes when the run ends", () => {
    const cwd = copyOfShop();
    const known = process.listeners("exit");
    const { built } = builtVersion(cwd, { name: "what is in this folder", commit: null });
    const page = () => readFileSync(join(built, "index.html"), "utf8");
    const was = page();
    // Another command builds the same folder while this one looks at its pages.
    writeFileSync(join(cwd, "page", "index.html"), "built anew");
    expect(readFileSync(join(buildHere(cwd).built, "index.html"), "utf8")).toBe("built anew");
    expect(page()).toBe(was);
    for (const end of process.listeners("exit")) if (!known.includes(end)) end(0);
    expect(existsSync(built)).toBe(false);
  });

  it("copies the pages also when the app's build leaves a link to them", () => {
    const cwd = copyOfShop();
    const links = 'fs.renameSync("out", "pages"); fs.symlinkSync("pages", "out");';
    writeFileSync(join(cwd, "build.mjs"), `\nimport fs from "node:fs"; ${links}`, { flag: "a" });
    const { built } = builtVersion(cwd, { name: "what is in this folder", commit: null });
    expect(existsSync(join(built, "index.html"))).toBe(true);
  });

  it("says at once what is wrong with a version, or that there is none to compare with", () => {
    expect(() => versionsOf(dir, first)).toThrow(`this app is not in ${first.slice(0, 7)}, so`);
    const alone = mkdtempSync(join(tmpdir(), "oxyc-versions-"));
    spawnSync("git", ["init", "-qb", "trunk"], { cwd: alone });
    expect(() => versionsOf(alone)).toThrow(/no branch origin\/main/);
    const nowhere = mkdtempSync(join(tmpdir(), "oxyc-versions-"));
    expect(() => versionsOf(nowhere)).toThrow(/not in a git repository/);
  });
});

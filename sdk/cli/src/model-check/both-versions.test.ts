import { mkdtempSync, renameSync, rmSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { type Both, bothVersions } from "./both-versions.js";
import { OwnRepository, textsOf } from "./own-repository.js";

vi.setConfig(BUSY_MACHINE);

describe("this folder against the live version", { timeout: 30_000 }, () => {
  let repository: OwnRepository;
  beforeEach(() => {
    repository = new OwnRepository();
  });
  const both = (top = repository.top): Both => bothVersions(top, "origin/main");

  /** Commits `texts` to what is live, while the branch `mine` stays where it is. */
  function mergedByOthers(texts: Record<string, string>): void {
    repository.git("checkout", "-q", "main");
    repository.commit(texts);
    repository.release().git("checkout", "-q", "mine");
  }

  it("holds what is not committed yet: changed, new, renamed and deleted files", () => {
    repository.commit({ "a.yml": "a", "b.yml": "b", "c.yml": "c", "d.sql": "d" });
    repository.release().write({ "a.yml": "a, changed", "new/e.sql": "e" });
    rmSync(join(repository.top, "b.yml"));
    renameSync(join(repository.top, "c.yml"), join(repository.top, "c2.yml"));
    const { live, now } = both();
    expect(textsOf(live)).toEqual({ "a.yml": "a", "b.yml": "b", "c.yml": "c", "d.sql": "d" });
    const mine = { "a.yml": "a, changed", "c2.yml": "c", "d.sql": "d", "new/e.sql": "e" };
    expect(textsOf(now)).toEqual(mine);
    expect([now.read("b.yml"), now.has("b.yml")]).toEqual([undefined, false]);
  });

  it("passes over what is ignored, installed, or no source, but knows all that was changed", () => {
    repository.commit({ ".gitignore": "out/\n", "a.yml": "a", "b.css": "b", "c.css": "c" });
    repository.commit({ "node_modules/x/a.js": "x" });
    repository.release().git("checkout", "-q", "-b", "mine");
    repository.commit({ "b.css": "b, mine" });
    mergedByOthers({ "c.css": "c, theirs" });
    repository.write({ "new.png": "n", "a.yml": "a, mine", "out/x.js": "x" });
    const { live, now, touched } = both();
    expect([live.paths(), now.paths()]).toEqual([["a.yml"], ["a.yml"]]);
    expect(touched.sort()).toEqual(["a.yml", "b.css", "new.png"]);
  });

  it("takes in what was merged since the branch began, and keeps its own changes", () => {
    repository.commit({ "a.yml": "a", "b.yml": "b", "c.yml": "c" });
    repository.git("checkout", "-q", "-b", "mine");
    repository.commit({ "a.yml": "mine" });
    const theirs = { "b.yml": "theirs", "d.yml": "theirs" };
    mergedByOthers(theirs);
    repository.write({ "e.yml": "mine" });
    const { now, behind } = both();
    expect(behind).toBe(1);
    expect(textsOf(now)).toEqual({ ...theirs, "a.yml": "mine", "c.yml": "c", "e.yml": "mine" });
  });

  it("asks nobody to sign, though every commit of this person is signed", () => {
    repository.commit({ "a.yml": "a" });
    repository.git("checkout", "-q", "-b", "mine");
    mergedByOthers({ "b.yml": "theirs" });
    repository.git("config", "commit.gpgsign", "true");
    repository.git("config", "gpg.program", "false");
    expect(() => repository.git("commit", "-q", "--allow-empty", "-m", "signed")).toThrow("sign");
    expect(textsOf(both().now)).toEqual({ "a.yml": "a", "b.yml": "theirs" });
  });

  it("puts two changes together as a merge does, moved files too, and has its own where they clash", () => {
    const base = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";
    const mine = base.replace("one", "mine");
    const theirs = base.replace("seven", "theirs");
    const all = { "a.yml": base, "b.yml": base, "c.yml": `c${base}`, "d.yml": `d${base}` };
    repository.commit({ ...all, "e.yml": "e" });
    repository.git("branch", "mine");
    repository.git("mv", "c.yml", "theirs.yml");
    const clash = { "b.yml": base.replace("one", "theirs"), "e.yml": "e, theirs" };
    mergedByOthers({ "a.yml": theirs, "d.yml": `d${theirs}`, ...clash });
    repository.git("mv", "d.yml", "mine.yml");
    repository.git("rm", "-q", "e.yml");
    repository.write({ "a.yml": mine, "b.yml": mine, "c.yml": `c${base}mine\n` });
    const seen = () => [repository.git("status", "-s"), repository.git("for-each-ref")];
    const before = seen();
    const { now, clashes } = both();
    expect(textsOf(now)).toEqual({
      "a.yml": mine.replace("seven", "theirs"),
      "b.yml": mine,
      "mine.yml": `d${theirs}`,
      "theirs.yml": `c${base}mine\n`
    });
    expect(clashes).toEqual(["b.yml", "e.yml"]);
    // Nothing that a person sees of git is another one now.
    expect(seen()).toEqual(before);
  });

  it("has every file that a sparse checkout leaves out, and those behind a link", () => {
    repository.write({ "apps/a.js": "a", "shared/b.js": "b" });
    symlinkSync("../shared/b.js", join(repository.top, "apps/b.js"));
    repository.commit();
    repository.release().git("sparse-checkout", "set", "apps");
    expect(textsOf(both().now)).toEqual({ "apps/a.js": "a", "apps/b.js": "b", "shared/b.js": "b" });
  });

  it("knows the commit where the branch began, as far as this clone goes back", () => {
    const first = repository.commit({ "a.yml": "a", "b.yml": "b" });
    repository.git("checkout", "-q", "-b", "mine");
    repository.commit({ "a.yml": "a, mine" });
    mergedByOthers({ "b.yml": "b, theirs" });
    const copy = mkdtempSync(join(tmpdir(), "copy-"));
    const clone = (...how: string[]): Both => {
      const top = join(copy, String(how.length));
      repository.git("clone", "-q", ...how, `file://${repository.top}`, top);
      return both(top);
    };
    expect(clone()).toMatchObject({ start: first, behind: 1 });
    // Only the last commit of each branch.
    const { start, live, now } = clone("--depth", "1", "--no-single-branch");
    expect(start).toBeUndefined();
    expect([live, now].map(textsOf)).toEqual([
      { "a.yml": "a", "b.yml": "b, theirs" },
      { "a.yml": "a, mine", "b.yml": "b" }
    ]);
  });

  it("knows when any worktree last heard what is live, if one ever did", () => {
    repository.commit({ "a.yml": "a" });
    repository.release();
    expect(both().fetched).toBeUndefined();
    const other = `${repository.top}-other`;
    repository.git("worktree", "add", "-q", "--detach", other);
    const fetch = (branch: string, time: number, ...where: string[]): void => {
      const file = join(repository.top, ".git", ...where, "FETCH_HEAD");
      writeFileSync(file, `\t\tbranch '${branch}' of a shop\n`);
      utimesSync(file, time, time);
    };
    fetch("main", 1_700_000_000);
    expect(both(other).fetched).toBe("2023-11-14T22:13:20.000Z");
    fetch("main", 1_800_000_000, "worktrees", basename(other));
    fetch("tills", 1_900_000_000);
    expect(both().fetched).toBe("2027-01-15T08:00:00.000Z");
  });
});

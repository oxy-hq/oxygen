import { execSync, spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { Command } from "commander";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { openBrowser } from "../auth/login.js";
import { compareVersions } from "../compare/compare.js";
import { comparedWith, FEWER, ORDERS } from "../compare/made-up-walk.js";
import { copyOfShop } from "../testing/corner-shop.js";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { ExitCode } from "../util/errors.js";
import { registerCompare } from "./compare-cli.js";

vi.setConfig(BUSY_MACHINE);

vi.mock("../auth/login.js", () => ({ openBrowser: vi.fn() }));
vi.mock("../compare/compare.js", async (original) => {
  const real = await original<typeof import("../compare/compare.js")>();
  return { ...real, compareVersions: vi.fn(real.compareVersions) };
});

/** Runs the command, and gives what it prints. */
async function compare(...args: string[]): Promise<string> {
  const printed: string[] = [];
  const write = vi.spyOn(process.stdout, "write").mockImplementation((text) => {
    printed.push(String(text));
    return true;
  });
  try {
    const program = new Command().exitOverride();
    registerCompare(program);
    await program.parseAsync(["compare", ...args], { from: "user" });
    return printed.join("");
  } finally {
    write.mockRestore();
  }
}

const BIN = resolve(import.meta.dirname, "../../dist/main.mjs");
/** A `git` in whose middle the signal comes to all that the terminal runs, as Ctrl-C does. */
const GIT = `#!/bin/sh
if [ "$1" = archive ]; then kill -s "$SIGNAL" 0; sleep 5; fi
PATH=\${PATH#*:} exec git "$@"`;

describe("oxyc compare", () => {
  beforeEach(() => {
    process.env.NO_COLOR = "1";
    process.env.OXYC_QUIET = "1";
    vi.mocked(openBrowser).mockClear();
  });

  it("says what moved, and opens the report unless it is told not to", async () => {
    const found = await comparedWith(ORDERS, FEWER);
    vi.mocked(compareVersions).mockResolvedValueOnce(found).mockResolvedValueOnce(found);
    const said = await compare("--app-dir", copyOfShop());
    expect(said).toContain("Order qty             1 of 2 lower   CS-1001  1,512 → 1,308");
    const report = said.split("report  ")[1]?.trim() ?? "";
    expect(report).toMatch(/order-plan-1a2b3c4-to-folder\.html$/);
    expect(readFileSync(report, "utf8")).toContain("CS-1001");
    expect(openBrowser).toHaveBeenCalledExactlyOnceWith(report);
    await compare("--no-open");
    expect(openBrowser).toHaveBeenCalledOnce();
  });

  it("says it all, and fails, when a screen of the new version does not open", async () => {
    const { comparison, walk } = await comparedWith(ORDERS, FEWER);
    const broken = { ...comparison, broken: ["Stock"] };
    vi.mocked(compareVersions).mockResolvedValueOnce({ comparison: broken, walk });
    await expect(compare()).rejects.toMatchObject({
      message: "1 screen of the new version does not open well: Stock",
      code: ExitCode.CHECK_FAILED
    });
    expect(openBrowser).toHaveBeenCalledOnce();
  });

  it("leaves the report shut when nothing moved", async () => {
    vi.mocked(compareVersions).mockResolvedValueOnce(await comparedWith(ORDERS, ORDERS));
    expect(await compare()).toContain("The same words and numbers: Order plan, Stock (10 numbers)");
    expect(openBrowser).not.toHaveBeenCalled();
  });

  it("gives a machine all that moved as JSON, with nothing around it", async () => {
    vi.mocked(compareVersions).mockResolvedValueOnce(await comparedWith(ORDERS, FEWER));
    const { screens, report } = JSON.parse(await compare("v1.4", "--json"));
    expect(vi.mocked(compareVersions).mock.lastCall?.[0]).toMatchObject({ before: "v1.4" });
    const [quantity] = screens[0].changes;
    expect(quantity).toMatchObject({ name: "Order qty", compared: 2 });
    expect(quantity.found[0]).toMatchObject({ where: "CS-1001", before: "1,512", after: "1,308" });
    expect(quantity.found[0].spots).toBeUndefined();
    expect(report).toMatch(/\.html$/);
    expect(openBrowser).not.toHaveBeenCalled();
  });

  it("knows a mistake in the command before it builds anything", async () => {
    const dir = copyOfShop();
    const usage = (message: RegExp) => ({
      message: expect.stringMatching(message),
      code: ExitCode.USAGE
    });
    const nowhere = compare("--app-dir", join(dir, "nowhere"));
    await expect(nowhere).rejects.toMatchObject(usage(/^no oxy-app\.json in \S+nowhere$/));
    spawnSync("git", ["init", "-q"], { cwd: dir });
    await expect(compare("--app-dir", dir)).rejects.toMatchObject(usage(/no branch origin\/main/));
    await expect(compare("v9", "--app-dir", dir)).rejects.toMatchObject(usage(/no commit `v9`$/));
  });

  it.each([
    ["INT", 130],
    ["TERM", 143],
    ["HUP", 129]
  ])("ends on %s at once: it blames nobody, and leaves no page behind", async (signal, code) => {
    const [cwd, bin] = [copyOfShop(), mkdtempSync(join(tmpdir(), "bin-"))];
    const TMPDIR = mkdtempSync(join(tmpdir(), "own-"));
    const who = "-c user.name=Test -c user.email=test@example.com";
    execSync(`git init -q ../.. && git add ../.. && git ${who} commit -qm more`, { cwd });
    writeFileSync(join(bin, "git"), GIT, { mode: 0o755 });
    const env = { ...process.env, PATH: `${bin}:${process.env.PATH}`, TMPDIR, SIGNAL: signal };
    const run = spawn(process.execPath, [BIN, "compare", "HEAD"], { cwd, env, detached: true });
    let said = "";
    run.stderr.on("data", (text) => {
      said += text;
    });
    const ended = await once(run, "close");
    expect([...ended, said, readdirSync(TMPDIR)]).toEqual([code, null, "", []]);
  });
});

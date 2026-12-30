import { existsSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { Command } from "commander";
import { describe, expect, it, vi } from "vitest";
import { WHAT_IS_REAL, whatItTakes } from "../first-user/say.js";
import { withClaude } from "../first-user/testing/with-claude.js";
import { copyOfShop } from "../testing/corner-shop.js";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { registerFirstUser } from "./first-user-cli.js";

vi.setConfig(BUSY_MACHINE);

process.env.OXYC_QUIET = "1";
vi.mock("../first-user/first-user.js", () => ({ firstUse: vi.fn().mockRejectedValue("begun") }));

const program = new Command().exitOverride();
registerFirstUser(program);
const said = vi.spyOn(process.stderr, "write").mockReturnValue(true);
const oxyc = (...args: string[]) => program.parseAsync(["first-user", ...args], { from: "user" });

describe("oxyc first-user", () => {
  it.each([
    [["--runs", "9"], /Allowed choices are 1, 2, 3, 4/],
    [["--screen", "watch"], /Allowed choices are desk, phone/],
    [["--today", "2026-13-40"], /not a day/],
    [[], /not signed in/]
  ])("does not begin when something is wrong (%j), and keeps no job then", async (wrong, says) => {
    const heard = withClaude({}, { signedIn: false });
    const dir = copyOfShop();
    await expect(oxyc("--app-dir", dir, "--job", "Order.", ...wrong)).rejects.toThrow(says);
    expect(existsSync(join(dir, "first-user.md"))).toBe(false);
    expect(heard()).toEqual([]);
  });

  it("says what it takes, out of whose plan, and what is real, before the first run begins", async () => {
    const help = program.commands[0]?.helpInformation() ?? "";
    expect(help.replace(/\s+/g, " ")).toContain(whatItTakes(2));
    withClaude({});
    const asked = oxyc("--app-dir", copyOfShop(), "--job", "Import a bill.", "--runs", "1");
    await expect(asked).rejects.toBe("begun");
    const words = said.mock.calls.join("").replace(/\s+/g, " ");
    expect(words).toContain("5 minutes and about $1.55 at list price, out of your own Claude plan");
    expect(words).toContain(WHAT_IS_REAL);
  });

  it("says so in a folder without an app, and asks for the job before it builds one", async () => {
    withClaude({});
    const empty = mkdtempSync(join(tmpdir(), "no-app-"));
    await expect(oxyc("--app-dir", empty, "--job", "Order.")).rejects.toThrow(/no oxy-app\.json/);
    expect(existsSync(join(empty, "first-user.md"))).toBe(false);
    const shop = copyOfShop();
    await expect(oxyc("--app-dir", shop)).rejects.toThrow(/what is the customer's job/);
    expect(existsSync(join(dirname(shop), "order-plan", "out"))).toBe(false);
  });
});

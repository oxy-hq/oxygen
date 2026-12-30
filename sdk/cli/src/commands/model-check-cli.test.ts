import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Command } from "commander";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { openBrowser } from "../auth/login.js";
import { instead } from "../model-check/made-up.js";
import { OwnRepository } from "../model-check/own-repository.js";
import { copyOfShop } from "../testing/corner-shop.js";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { ExitCode } from "../util/errors.js";
import { registerModel } from "./model-check-cli.js";

vi.setConfig(BUSY_MACHINE);

vi.mock("../auth/login.js", () => ({ openBrowser: vi.fn() }));

const APP = "apps/order-plan/page/main.js";
const STOCK = "semantics/views/stock_on_hand.view.yml";
const SALES = "semantics/views/item_sales.view.yml";

/** Runs the command, and gives what it prints and the code it ends with. */
async function check(...args: string[]): Promise<{ said: string; code: number }> {
  const printed: string[] = [];
  const write = vi.spyOn(process.stdout, "write").mockImplementation((text) => {
    printed.push(String(text));
    return true;
  });
  const before = process.exitCode;
  process.exitCode = undefined;
  try {
    const program = new Command().exitOverride();
    registerModel(program);
    await program.parseAsync(["model", "check", "--app-dir", ...args], { from: "user" });
    return { said: printed.join(""), code: Number(process.exitCode ?? 0) };
  } finally {
    write.mockRestore();
    process.exitCode = before;
  }
}

describe("oxyc model check", () => {
  let shop: OwnRepository;
  let top: string;

  /** The made-up shop, live as it is. */
  beforeEach(() => {
    shop = new OwnRepository(join(copyOfShop(), "..", ".."));
    ({ top } = shop);
    shop.commit();
    shop.release();
    vi.stubEnv("XDG_CACHE_HOME", mkdtempSync(join(tmpdir(), "model-check-cli-")));
    vi.mocked(openBrowser).mockClear();
  });
  afterEach(() => vi.unstubAllEnvs());

  function change(path: string, from: string, to: string): void {
    const file = join(top, path);
    writeFileSync(file, instead(from, to)(readFileSync(file, "utf8")));
  }
  const rename = (): void => change(STOCK, "- name: units_on_hand", "- name: on_hand");

  it("ends with 0 when nothing fails, and with 9 when something will, from any folder", async () => {
    const fine = await check(top);
    expect(fine.said).toContain("breaks no question that an app asks");
    expect(fine.code).toBe(0);
    rename();
    const { code, said } = await check(join(top, "apps", "order-plan", "page"));
    expect(code).toBe(ExitCode.CHECK_FAILED);
    expect(said).toMatch(/Will fail\n {2}Order plan +apps\/order-plan\/page\/main\.js:47\n/);
  });

  it("ends with 9 for a data model that the platform refuses", async () => {
    change(SALES, "  - name: item\n", "  - name: item\n    unheard: of\n    type: odd\n");
    const { code, said } = await check(top);
    expect(said).toContain("The platform will refuse this data model");
    expect(code).toBe(9);
  });

  it("does not hold a fault that is live already against this branch", async () => {
    rename();
    shop.commit();
    shop.release();
    const { code, said } = await check(top);
    expect(said).toContain("Fails on origin/main already");
    expect(code).toBe(0);
    expect((await check(top, "--against", "HEAD~1")).code).toBe(9);
  });

  it("ends with 0 for a changed number, and does not hold against it what others merged since", async () => {
    shop.git("checkout", "-q", "-b", "mine");
    shop.git("checkout", "-q", "main");
    change(SALES, "  - name: net_sales", "  - name: days\n    type: count\n  - name: net_sales");
    change(APP, '["item_sales.units_sold"]', '["item_sales.units_sold", "item_sales.days"]');
    shop.commit();
    shop.release().git("checkout", "-q", "mine");
    change(SALES, "expr: units\n", "expr: units * 2\n");
    const { said, code } = await check(top);
    expect(said).toContain("1 newer commit on origin/main taken in; no merge was made");
    expect(said).toMatch(/Reads a number you changed\n {2}units_sold /);
    expect(said).not.toMatch(/days|Will fail|first/);
    expect(code).toBe(0);
  });

  it("opens the picture when there is something to see, and prints JSON and nothing else", async () => {
    await check(top, "--open");
    expect(openBrowser).not.toHaveBeenCalled();
    rename();
    const { said } = await check(top, "--open");
    const file = /^picture {2}(.+\.html)$/m.exec(said)?.[1] ?? "";
    expect(openBrowser).toHaveBeenCalledWith(file);
    expect(readFileSync(file, "utf8")).toContain("<title>Order plan will fail</title>");
    const json = await check(top, "--json", "--open");
    expect(json.code).toBe(9);
    expect(JSON.parse(json.said)).toMatchObject({
      against: "origin/main",
      behind: 0,
      sqlTexts: 1,
      willFail: [{ asked: ["stock_on_hand.units_on_hand"], meant: "stock_on_hand.on_hand" }]
    });
  });

  it("says what is missing where it cannot compare", async () => {
    const wrong = check(top, "--against", "origin/other");
    await expect(wrong).rejects.toMatchObject({
      code: ExitCode.NOT_FOUND,
      message: expect.stringContaining("no `origin/other` here")
    });
    rmSync(join(top, ".git"), { recursive: true });
    await expect(check(top)).rejects.toMatchObject({ code: ExitCode.USAGE });
  });
});

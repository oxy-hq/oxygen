import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, it } from "vitest";
import { localApp } from "../local-app/app.js";
import { copyOfShop } from "../testing/corner-shop.js";
import { jobFor, keepJob, takesFiles } from "./job.js";

const JOB = "You buy the stock for a shop. Decide what to order.";

it("the first job given is kept beside the app; another one is for that time only", () => {
  const dir = mkdtempSync(join(tmpdir(), "job-"));
  const file = join(dir, "first-user.md");
  expect(() => jobFor(dir)).toThrow(/what is the customer's job/);
  const first = jobFor(dir, JOB);
  expect(first).toEqual({ text: JOB, keepIn: file });
  expect(existsSync(file)).toBe(false);
  keepJob(first);
  expect(jobFor(dir)).toEqual({ text: JOB });
  keepJob(jobFor(dir, "You count the stock."));
  expect(readFileSync(file, "utf8")).toBe(`${JOB}\n`);
});

it("knows an app that takes files by its pages", () => {
  const app = localApp(copyOfShop());
  mkdirSync(join(app.built, "assets"), { recursive: true });
  writeFileSync(join(app.built, "assets", "main.js"), 'make("input",{type:"text"})');
  expect(takesFiles(app)).toBe(false);
  writeFileSync(join(app.built, "assets", "bills.js"), 'make("input",{type:"file"})');
  expect(takesFiles(app)).toBe(true);
});

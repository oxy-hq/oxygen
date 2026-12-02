import { createHash } from "node:crypto";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { CliError } from "../util/errors.js";
import { readDecisionFile } from "./decision.js";

let root: string;
beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), "oxyc-decision-test-"));
});
afterEach(() => rmSync(root, { recursive: true, force: true }));

describe("readDecisionFile", () => {
  it("reads the name and module, and hashes the file's bytes", () => {
    const text = "name: restock\nmodule: restock.decision.ts\n";
    const path = join(root, "restock.decision.yml");
    writeFileSync(path, text);
    expect(readDecisionFile(path)).toEqual({
      name: "restock",
      module: "restock.decision.ts",
      fileSha256: createHash("sha256").update(text).digest("hex")
    });
  });

  it("refuses a file without a module, naming it", () => {
    const path = join(root, "x.decision.yml");
    writeFileSync(path, "name: x\n");
    expect(() => readDecisionFile(path)).toThrow(CliError);
    expect(() => readDecisionFile(path)).toThrow(/no `module:`/);
  });
});

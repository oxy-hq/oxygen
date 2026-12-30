import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { picturePage, writePicture } from "./page.js";
import type { PictureData } from "./shape.js";

const EMPTY: PictureData = { title: "", facts: "", causes: [], views: [], apps: [] };

describe("the page of the picture", () => {
  it("has everything in it, and may ask for nothing", () => {
    const page = picturePage({ ...EMPTY, title: "Order plan will fail" });
    expect(page).toContain("default-src 'none'");
    expect(page).not.toMatch(/\s(?:src|href)=|url\(|@import/);
    expect(page).toContain("<title>Order plan will fail</title>");
  });

  it("holds what a file said as text, whatever it says", () => {
    const evil = '</script><script>alert("a")</script><!--';
    const page = picturePage({ ...EMPTY, title: evil, facts: evil });
    expect(page).not.toMatch(/<script>alert|<!--/);
    const found = /id="found">(.*?)<\/script>/s.exec(page)?.[1] ?? "";
    expect(JSON.parse(found)).toMatchObject({ facts: evil });
  });
});

describe("the file of the picture", () => {
  beforeEach(() => {
    vi.stubEnv("XDG_CACHE_HOME", mkdtempSync(join(tmpdir(), "model-picture-")));
  });
  afterEach(() => vi.unstubAllEnvs());

  it("is one for each repository, and is written over", () => {
    const first = writePicture({ ...EMPTY, title: "one" }, "/made/up/shop");
    expect(writePicture({ ...EMPTY, title: "two" }, "/made/up/shop")).toBe(first);
    expect(readFileSync(first, "utf8")).toContain("<title>two</title>");
    expect(writePicture(EMPTY, "/made/up/other")).not.toBe(first);
  });
});

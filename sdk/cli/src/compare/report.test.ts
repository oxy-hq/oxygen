import { beforeAll, describe, expect, it } from "vitest";
import type { Compared } from "./compare.js";
import { comparedWith, FEWER, ORDERS } from "./made-up-walk.js";
import { reportPage } from "./report.js";
import { reportData } from "./report-data.js";
import type { ReportData } from "./shapes.js";

describe("the report", () => {
  let found: Compared;
  let data: ReportData;

  beforeAll(async () => {
    found = await comparedWith(ORDERS, FEWER);
    data = reportData(found.comparison, found.walk);
  });

  it("leads from each line to its place on the pictures of both versions", () => {
    const [plan] = data.screens;
    const line = plan?.lines[0];
    expect(line).toMatchObject({ title: "Order qty", detail: "1 of 2 lower" });
    const [first] = line?.entries ?? [];
    // The first row of the list, under its second heading.
    const place = [100, 120, 40, 20];
    expect(first).toEqual({
      where: "CS-1001",
      move: "1,512 → 1,308",
      view: 0,
      boxes: [place, place]
    });
    expect(plan?.views[0]?.marks).toContainEqual(first?.boxes);
  });

  it("marks a row that is gone on the old picture alone", () => {
    const gone = data.screens[0]?.lines.find(({ title }) => title === "1 row fewer: CS-1003");
    const row = [0, 160, 356, 20];
    expect(gone?.entries).toEqual([{ where: "CS-1003", move: "", view: 0, boxes: [row, null] }]);
  });

  it("names the screens that are the same and has no pictures of them", () => {
    expect(data.screens.map(({ label }) => label)).toEqual(["Order plan"]);
    expect(data.same).toEqual([["The same words and numbers", ["Stock (1 number)"]]]);
  });

  it("shows a new screen beside nothing", () => {
    const picture = { url: "data:,", width: 1440, height: 900 };
    const alone = [{ label: "Suppliers", version: 1 as const, picture, stops: [] }];
    const { screens } = reportData(found.comparison, { ...found.walk, alone });
    expect(screens.at(-1)).toMatchObject({
      label: "Suppliers",
      detail: "new screen",
      views: [{ pictures: [null, picture] }]
    });
  });

  it("is one page that asks nobody for anything, and takes what an app says for text only", () => {
    const page = reportPage({
      ...data,
      app: "Order <b>Plan</b>",
      notes: ["</script><script>alert(1)"]
    });
    expect(page).toContain("default-src 'none'");
    expect(page).not.toMatch(/(?:src|href)="(?!data:)|url\(|@import|https?:\/\/(?!www\.w3\.org)/);
    expect(page).toContain("<title>Order &lt;b>Plan&lt;/b>");
    expect(page.match(/<\/script>/g)).toHaveLength(2);
  });
});

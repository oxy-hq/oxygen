import { describe, expect, it } from "vitest";
import { actAsOrder } from "./paletteOrgMatch";

const orgs = [
  { name: "Acme Corp", slug: "acme-corp" },
  { name: "Alpha Beta", slug: "alpha" },
  { name: "Corp", slug: "corp" },
  { name: "Beta Labs", slug: "beta-labs" }
];
const names = (q: string) => actAsOrder(orgs, q).map((o) => o.name);

describe("actAsOrder", () => {
  it("offers every org, an exact name or slug first even when it sorts later", () => {
    expect(names("corp")).toEqual(["Corp", "Acme Corp", "Alpha Beta", "Beta Labs"]);
    expect(names("ALPHA")[0]).toBe("Alpha Beta");
  });

  it("then a name or slug that starts with the query, keeping the server's order otherwise", () => {
    expect(names("beta")).toEqual(["Beta Labs", "Acme Corp", "Alpha Beta", "Corp"]);
    expect(names("orp")).toEqual(["Acme Corp", "Alpha Beta", "Corp", "Beta Labs"]);
  });

  it("offers nothing before something is typed", () => {
    expect(actAsOrder(orgs, "  ")).toEqual([]);
    expect(actAsOrder([], "corp")).toEqual([]);
  });
});

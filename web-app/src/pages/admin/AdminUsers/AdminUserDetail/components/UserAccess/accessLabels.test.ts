import { describe, expect, it } from "vitest";
import { viaText, workspaceSourceText } from "./accessLabels";

describe("viaText", () => {
  it("joins every reason and names the open door in words", () => {
    expect(viaText(["officer", "team"])).toBe("Officer, Team");
    expect(viaText(["open"])).toBe("Everyone in the org");
  });

  it("is a dash when the server names none", () => {
    expect(viaText(undefined)).toBe("—");
    expect(viaText([])).toBe("—");
  });
});

describe("workspaceSourceText", () => {
  it("tells an override from the org role, and a dash from an older server", () => {
    expect(workspaceSourceText("override")).toBe("override");
    expect(workspaceSourceText("org")).toBe("from org role");
    expect(workspaceSourceText(undefined)).toBe("—");
  });
});

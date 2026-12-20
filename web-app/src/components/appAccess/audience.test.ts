import { describe, expect, it } from "vitest";
import type { AudiencePerson } from "@/types/accessControl";
import { countText, howText, identityText, roleText, viaLabel } from "./audience";

describe("viaLabel", () => {
  it("names an officer by their org role, falling back to Officer", () => {
    expect(viaLabel({ kind: "officer", role: "admin" }, "owner")).toBe("Owner");
    expect(viaLabel({ kind: "officer", role: "admin" }, "admin")).toBe("Admin");
    expect(viaLabel({ kind: "officer", role: "admin" }, null)).toBe("Officer");
  });

  it("names the team, the direct grant and the open door", () => {
    expect(
      viaLabel(
        { kind: "team", team_id: "t1", team_name: "Client Delivery", role: "member" },
        "member"
      )
    ).toBe("Team: Client Delivery");
    expect(viaLabel({ kind: "team", role: "member" }, "member")).toBe("Team");
    expect(viaLabel({ kind: "direct", role: "member" }, "member")).toBe("Direct");
    expect(viaLabel({ kind: "open", role: "member" }, "member")).toBe("Everyone in the org");
  });
});

describe("howText", () => {
  it("joins every way in, so a person on two teams shows both", () => {
    const person: Pick<AudiencePerson, "via" | "org_role"> = {
      org_role: "member",
      via: [
        { kind: "team", team_name: "Ops", role: "member" },
        { kind: "team", team_name: "Finance", role: "admin" },
        { kind: "direct", role: "member" }
      ]
    };
    expect(howText(person)).toBe("Team: Ops, Team: Finance, Direct");
  });

  it("is a dash when the server sends no via", () => {
    expect(howText({ org_role: null })).toBe("—");
    expect(howText({ org_role: null, via: [] })).toBe("—");
  });
});

describe("identityText and roleText", () => {
  it("calls a frontline person Crew even if an email is present", () => {
    expect(identityText({ kind: "frontline", email: null })).toBe("Crew");
    expect(identityText({ kind: "frontline", email: "x@y.z" })).toBe("Crew");
    expect(identityText({ kind: "member", email: "a@b.c" })).toBe("a@b.c");
    expect(identityText({ kind: "member", email: null })).toBe("—");
  });

  it("reads the app role", () => {
    expect(roleText("admin")).toBe("Admin");
    expect(roleText("member")).toBe("Member");
    expect(roleText(undefined)).toBe("—");
  });
});

describe("countText", () => {
  const people = (n: number) => Array.from({ length: n }, () => ({}) as AudiencePerson);

  it("counts people, singular for one", () => {
    expect(countText({ total: 1, truncated: false, people: people(1) })).toBe("1 person");
    expect(countText({ total: 12, truncated: false, people: people(12) })).toBe("12 people");
    expect(countText({ total: 0, truncated: false, people: [] })).toBe("0 people");
  });

  it("says how many of the total it is showing when the list was cut", () => {
    expect(countText({ total: 4210, truncated: true, people: people(100) })).toBe(
      "Showing 100 of 4,210 people"
    );
  });
});

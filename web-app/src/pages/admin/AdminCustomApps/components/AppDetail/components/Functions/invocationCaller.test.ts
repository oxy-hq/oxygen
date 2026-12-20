import { describe, expect, it } from "vitest";
import { callerText } from "./invocationCaller";

describe("callerText", () => {
  it("shows the kind and the person for a user", () => {
    expect(callerText({ kind: "user", label: "ana@oxy.tech" })).toEqual({
      kind: "user",
      label: "ana@oxy.tech",
      text: "user · ana@oxy.tech"
    });
  });

  it("names a credential by its label", () => {
    expect(callerText({ kind: "token", label: "ci-publish" })).toMatchObject({
      text: "token · ci-publish"
    });
  });

  it("reads a schedule, webhook, event or task as just system, even with a label", () => {
    expect(callerText({ kind: "system", label: "nightly" })).toEqual({
      kind: "system",
      label: null,
      text: "system"
    });
  });

  it("keeps a missing label from printing 'user · null'", () => {
    expect(callerText({ kind: "user", label: null })).toMatchObject({ text: "user" });
    expect(callerText({ kind: "user", label: "  " })).toMatchObject({ text: "user" });
  });

  it("tells an older server (no field) from a row that records nothing", () => {
    expect(callerText(undefined)).toBeNull();
    expect(callerText(null)).toBe("none");
  });
});

import { describe, expect, it } from "vitest";
import type { FormField } from "@/services/api/appForms";
import { biggestLeak, completion, formName, seconds, share } from "./formsView";

const field = (name: string, dropOffs: number): FormField => ({
  field: name,
  sessions: 10,
  medianMs: 1000,
  leftBlank: 0,
  refilled: 0,
  dropOffs,
  reachedMs: 0
});

describe("formsView", () => {
  it("names a form by its name, or by its screen when it has none", () => {
    expect(formName({ form: "temperature-log", path: "/temps" })).toBe("temperature-log");
    expect(formName({ form: "", path: "/temps" })).toBe("Fields on /temps");
  });

  it("counts completion of the sessions that started, capped at all of them", () => {
    expect(completion({ started: 8, submitted: 6 })).toBe(75);
    expect(completion({ started: 2, submitted: 3 })).toBe(100);
    expect(completion({ started: 0, submitted: 0 })).toBe(0);
    expect(share(1, 3)).toBe(33);
  });

  it("reads time the way a person does", () => {
    expect(seconds(800)).toBe("0.8 s");
    expect(seconds(12_400)).toBe("12 s");
    expect(seconds(125_000)).toBe("2 min 5 s");
    expect(seconds(120_000)).toBe("2 min");
  });

  it("names the field most people leave from, and none when nobody left or two tie", () => {
    expect(biggestLeak([field("a", 1), field("b", 4), field("c", 2)])?.field).toBe("b");
    expect(biggestLeak([field("a", 0)])).toBeNull();
    expect(biggestLeak([field("a", 1), field("b", 1)])).toBeNull();
  });
});

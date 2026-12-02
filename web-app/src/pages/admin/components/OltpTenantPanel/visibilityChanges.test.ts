import { describe, expect, it } from "vitest";
import { visibilityChanges } from "./visibilityChanges";

const schemas = [
  { schema: "app_bookings", kind: "app", writer_name: "bookings", analytics_visible: false },
  { schema: "pipeline_toast", kind: "pipeline", writer_name: "toast", analytics_visible: true }
];

describe("visibilityChanges", () => {
  it("is empty for an untouched draft, so Save has nothing to confirm", () => {
    expect(visibilityChanges(schemas, {})).toEqual([]);
    expect(visibilityChanges(schemas, { app_bookings: false, pipeline_toast: true })).toEqual([]);
  });

  it("lists only what differs, with the writer ref the API takes", () => {
    expect(visibilityChanges(schemas, { app_bookings: true, pipeline_toast: true })).toEqual([
      { schema: "app_bookings", writer: "app:bookings", visible: true }
    ]);
    expect(visibilityChanges(schemas, { pipeline_toast: false })).toEqual([
      { schema: "pipeline_toast", writer: "pipeline:toast", visible: false }
    ]);
  });
});

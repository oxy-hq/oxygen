import { describe, expect, it } from "vitest";
import { nearest } from "./nearest.js";

describe("the name that was probably meant", () => {
  it("is one that a slip of the finger made", () => {
    expect(nearest("units_slod", ["net_sales", "units_sold"])).toBe("units_sold");
    expect(nearest("Units_Sold", ["units_sold"])).toBe("units_sold");
  });

  it("is one that has the same words, or most of them", () => {
    expect(nearest("code", ["item_name", "item_code"])).toBe("item_code");
    expect(nearest("per_day_units", ["units_per_week", "units_per_day"])).toBe("units_per_day");
  });

  it("is none when nothing is like it", () => {
    expect(nearest("margin", ["units_sold", "item_name"])).toBeUndefined();
    expect(nearest("day", ["pay", "week"])).toBe("pay");
    expect(nearest("sku", ["qty", "size"])).toBeUndefined();
  });
});

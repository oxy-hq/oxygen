import { describe, expect, it } from "vitest";
import { changeOf, readingOf, saysSomething } from "./reading.js";

describe("what a text says", () => {
  it.each([
    // A code, a version and an address name a thing and count nothing.
    ["CS-1009 ×12", "CS-1009 ×…", [12]],
    ["PO7120: 1,200 units", "PO7120: … units", [1200]],
    ["v0.7.1 of 3K", "v0.7.1 of …", [3000]],
    // So do a post code, a long id and a year.
    ["Shop 90210, 12 orders", "Shop 90210, … orders", [12]],
    ["2031 plan", "2031 plan", []],
    // A number and its unit say nothing in words.
    ["USD 1,200", "", [1200]],
    ["12 d", "", [12]],
    ["$1.6M", "", [1_600_000]],
    ["−4.5%", "", [-4.5]],
    ["(1,200)", "", [-1200]],
    ["USD 12500", "", [12_500]],
    ["(49.6%)", "", [49.6]]
  ])("reads %s", (text, words, sizes) => {
    const reading = readingOf(text);
    expect(reading.words).toBe(words);
    expect(reading.values.map(({ size }) => size)).toEqual(sizes);
  });

  it("takes one thing and several for the same words, and a date for one thing", () => {
    expect(readingOf("1 item late").shape).toBe(readingOf("2 items late").shape);
    expect(readingOf("Due Sun, Dec 14").shape).toBe("Due …");
    expect(readingOf("Due 2026-12-14").shape).toBe("Due …");
  });

  it("takes a dash for something said and a comma between two links for nothing", () => {
    expect(saysSomething("—")).toBe(true);
    expect(saysSomething(", ")).toBe(false);
  });
});

describe("how a number moved", () => {
  it.each([
    ["1,512", "1,308", "lower"],
    ["$4.2M", "$4.3M", "higher"],
    ["from 1,501", "from 1,320", "lower"],
    ["12 of 40", "12 of 38", "lower"],
    ["12 of 40", "13 of 38", "changed"],
    ["USD 200", "CAD 150", "changed"],
    ["Dec 14", "Dec 12", "earlier"],
    // Over new year's, when neither date says its year.
    ["Dec 28", "Jan 3", "later"],
    ["75.5", "76", "rounded another way"],
    ["1.6M", "1,612,000", "rounded another way"],
    ["1.6M", "1,712,000", "higher"],
    ["120", "—", "now empty"],
    ["n/a", "120", "no longer empty"],
    ["1,512", "1,512", "same"]
  ])("from %s to %s: %s", (before, after, way) => {
    expect(changeOf(before, after)?.way).toBe(way);
  });

  it("leaves other words to be words, and a count is no date", () => {
    expect(changeOf("Covered", "Order later")).toBeUndefined();
    expect(changeOf("12 late", "12 open")).toBeUndefined();
    expect(changeOf("Changed 16", "Changed Sep 7")).toBeUndefined();
  });
});

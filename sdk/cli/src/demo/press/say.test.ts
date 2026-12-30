import { expect, it } from "vitest";
import { ownApp } from "../../testing/own-app.js";
import { pressLines, refusedByPublish } from "./say.js";

const [NO, NOTHING] = ["its own function says no", "nothing comes of it"];
const save = { place: "/orders", way: ["Edit", "Count = 12", "Save"], what: "lost" };
const pressed = {
  presses: 14,
  screens: 2,
  seconds: 9,
  isKnown: true,
  gaps: [],
  faults: [
    { ...save, picture: "/tmp/1.png" },
    { place: "`oxyc publish` refuses it", way: [], what: "x" }
  ],
  doubts: [{ place: "/orders", way: ["Late only"], what: "it goes back", isDoubt: true as const }],
  notes: [
    { place: "/orders", way: ["Close"], why: NO, what: "Count the drawer first." },
    ...Array.from("abcdefghij", (name) => ({ place: "/", way: [name], why: NOTHING })),
    { place: "/stock on a phone", way: ["just by opening it"], why: NO, what: "Closed." }
  ]
};

it("tells what does not work first, each with the whole way there", () => {
  expect(pressLines("Orders", pressed)).toEqual([
    "Orders on made-up data: pressed 14 things on 2 screens in 9 s, and found 2 that do not work",
    "  ✗ /orders › Edit › Count = 12 › Save",
    "      lost",
    "      picture  /tmp/1.png",
    "  ✗ `oxyc publish` refuses it",
    "      x",
    "to look at, as only a person can tell whether it is wrong:",
    "  ? /orders › Late only",
    "      it goes back",
    "its own function says no, 2 ×",
    "  /orders › Close: Count the drawer first.",
    "  /stock on a phone › just by opening it: Closed.",
    "nothing comes of it, 10 ×",
    ...Array.from("abcdefgh", (name) => `  / › ${name}`),
    "  and 2 more: --json has them all"
  ]);
});

it("calls nothing well that a person has to look at first", () => {
  const [none, look] = [[], pressed.doubts].map(
    (doubts) => pressLines("Orders", { ...pressed, faults: [], doubts, notes: [] })[0]
  );
  expect(none).toMatch(/in 9 s, and found nothing broken$/);
  expect(look).toMatch(/in 9 s, and found 1 to look at$/);
});

it("says what publish refuses in its own words, with the line", () => {
  const functions = { save: "export default async (_req, ctx) => ctx.oltp.exec('DELETE FROM a');" };
  const [one, ...others] = refusedByPublish(ownApp({ functions }));
  expect(one?.what).toMatch(/^\[function-lint\/capability\] .*save\.ts \(line 1\)/);
  expect(others).toEqual([]);
  const declared = { save: { oltp: { enabled: true } } };
  expect(refusedByPublish(ownApp({ functions, declared }))).toEqual([]);
});

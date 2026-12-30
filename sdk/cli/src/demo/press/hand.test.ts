import { expect, it, vi } from "vitest";
import type { Browser, Page } from "../../local-app/pages.js";
import type { Demo } from "../open.js";
import { lookAgain } from "./again.js";
import { Hand } from "./hand.js";
import { Walk } from "./walk.js";

const demo = { app: { manifest: {} } } as Demo;
/** A hand whose browser does nothing. */
const hand = new Hand({ isConnected: () => true } as Browser, demo, new Set());

it("leaves out what the browser gives up on, and goes on for as long as there is one", async () => {
  const why = "left out, as the browser gave up: browser.newContext is not a function";
  const { left } = await new Walk(hand).all();
  expect(left).toEqual(["/", "/ on a phone"].map((place) => ({ place, way: [], why })));
  const ways = [{ screen: "", isPhone: false, steps: [] }];
  expect(await lookAgain(hand, [{ key: "", what: "Lost.", ways }], "")).toHaveLength(1);
  const gone = new Hand({ isConnected: () => false } as Browser, demo, new Set());
  await expect(new Walk(gone).all()).rejects.toThrow("the browser ended");
});

it("waits half a minute for a page that stands still, and asks it nothing more", async () => {
  vi.useFakeTimers();
  const evaluate = vi.fn(() => new Promise(() => undefined));
  hand.page = { evaluate } as unknown as Page;
  const list = hand.ask("list");
  await vi.advanceTimersByTimeAsync(29_000);
  expect(hand.isStuck).toBe(false);
  await vi.advanceTimersByTimeAsync(1_000);
  expect([await list, await hand.ask("words"), hand.isStuck]).toEqual([undefined, undefined, true]);
  expect(evaluate).toHaveBeenCalledTimes(1);
});

// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { tagSession } from "./session-tags";

afterEach(() => {
  delete window.oxyReplay;
});

describe("tagSession", () => {
  it("hands the tags to the recorder once it runs", () => {
    const tag = vi.fn();
    window.oxyReplay = { tag };
    tagSession({ store: "7" });
    expect(tag).toHaveBeenCalledWith({ store: "7" });
  });

  it("queues tags set before the recorder loaded, merging later ones", () => {
    tagSession({ store: "7", role: "crew" });
    tagSession({ role: "manager", kiosk: true });
    expect(window.oxyReplay?.pending).toEqual({ store: "7", role: "manager", kiosk: true });
  });
});

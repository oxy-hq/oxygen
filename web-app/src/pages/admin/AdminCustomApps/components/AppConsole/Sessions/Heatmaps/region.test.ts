// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { expandRegion } from "./region";

const page = () => {
  document.documentElement.style.cssText = "";
  document.body.innerHTML =
    '<div class="oxy-shell" style="position: fixed; height: 100%"><div class="col">' +
    '<main class="oxy-shell__main" style="overflow: auto; height: 100%; max-height: 600px"><p>x</p></main>' +
    '</div></div><aside class="beside" style="overflow: hidden"></aside>';
  return document.querySelector("main") as HTMLElement;
};

afterEach(() => {
  document.body.innerHTML = "";
  document.documentElement.style.cssText = "";
  document.body.style.cssText = "";
});

describe("expandRegion", () => {
  it("lets the region and every box around it, up to <html>, grow to its content", () => {
    const main = page();
    expect(
      expandRegion(document, "body > div.oxy-shell > div.col > main.oxy-shell__main")
    ).not.toBeNull();
    for (const el of [
      main,
      main.parentElement,
      document.querySelector(".oxy-shell"),
      document.body,
      document.documentElement
    ]) {
      const style = (el as HTMLElement).style;
      expect(style.getPropertyValue("overflow")).toBe("visible");
      expect(style.getPropertyValue("height")).toBe("auto");
      expect(style.getPropertyValue("max-height")).toBe("none");
      expect(style.getPropertyPriority("height")).toBe("important");
      // jsdom lays nothing out, so every box was drawn 0 wide: what matters is that the
      // width it had is the width it keeps.
      expect(style.getPropertyValue("width")).toBe("0px");
    }
    // The fixed shell is put back in the flow; boxes that were not fixed keep theirs.
    expect(
      (document.querySelector(".oxy-shell") as HTMLElement).style.getPropertyValue("position")
    ).toBe("relative");
    expect(main.style.getPropertyValue("position")).toBe("");
    // A box that is not around the region is left alone.
    expect(
      (document.querySelector(".beside") as HTMLElement).style.getPropertyValue("overflow")
    ).toBe("hidden");
  });

  it("reports the region's place in the document and its content's size", () => {
    const main = page();
    main.getBoundingClientRect = () => ({ left: 48, top: 56, width: 952 }) as DOMRect;
    Object.defineProperty(main, "scrollWidth", { value: 1232 });
    Object.defineProperty(main, "scrollHeight", { value: 2400 });
    expect(expandRegion(document, "main.oxy-shell__main")).toEqual({
      left: 48,
      top: 56,
      width: 1232,
      height: 2400
    });
    expect(main.style.getPropertyValue("width")).toBe("952px");
  });

  it("is nothing when the page no longer has the region, or the selector does not parse", () => {
    page();
    expect(expandRegion(document, "main.gone")).toBeNull();
    expect(expandRegion(document, "main..[")).toBeNull();
    expect(document.documentElement.style.getPropertyValue("height")).toBe("");
  });
});

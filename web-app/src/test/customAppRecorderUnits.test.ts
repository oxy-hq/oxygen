// @vitest-environment jsdom

/**
 * Pure parts of the session recorder (`crates/custom-apps/api-serve/src/replay/recorder/`),
 * run in jsdom: how an element is named, how text is cut, and how a serialized
 * snapshot or mutation is scrubbed. Nothing here depends on a trusted click,
 * focus or layout: those are proven in a real browser by
 * `web-app/tests/recorder/`.
 *
 * Each part is one `function oxyReplayX(ctx)`; it is loaded from its file and
 * called with just the `ctx` the function under test reads.
 */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { beforeEach, describe, expect, it } from "vitest";

const SRC =
  process.env.OXY_RECORDER_SRC || join(__dirname, "../../../crates/custom-apps/api-serve/src");

type Ctx = Record<string, unknown>;
type Privacy = {
  cut(text: unknown, n: number): string;
  scrub(event: unknown): void;
  options(): Record<string, unknown>;
};
type Clicks = { describe(el: Element): string };

function part<T>(file: string, name: string): (ctx: Ctx) => T {
  const src = readFileSync(join(SRC, "replay/recorder", file), "utf8");
  // oxlint-disable-next-line typescript/no-implied-eval -- a part is a served script, not a module: evaluating it is the test
  return new Function(`${src}\nreturn ${name};`)() as (ctx: Ctx) => T;
}

/** The mirror rrweb keeps: serialized id -> live node. */
function mirrorOf(root: ParentNode) {
  const nodes = new Map<number, Element>();
  root.querySelectorAll("[data-sid]").forEach((el) => {
    nodes.set(Number(el.getAttribute("data-sid")), el);
  });
  return { getNode: (id: number) => nodes.get(id) ?? null };
}

function privacyFor(insights: Record<string, unknown> = {}): Privacy {
  return part<Privacy>(
    "privacy.js",
    "oxyReplayPrivacy"
  )({
    app: { insights: { replay: true, ...insights } },
    record: { mirror: mirrorOf(document) }
  });
}

function clicks(): Clicks {
  const privacy = privacyFor();
  return part<Clicks>("clicks.js", "oxyReplayClicks")({ privacy, currentPath: () => "/" });
}

/** A serialized element as rrweb writes it, for the live element `sid`. */
const el = (
  sid: number,
  tagName: string,
  attributes: Record<string, unknown>,
  childNodes: unknown[] = []
) => ({
  type: 2,
  id: sid,
  tagName,
  attributes,
  childNodes
});

beforeEach(() => {
  document.body.innerHTML = "";
});

describe("cut", () => {
  it("#40 cuts by code point, never inside an emoji", () => {
    const { cut } = privacyFor();
    expect(cut(`${"a".repeat(99)}\u{1F600}b`, 100)).toBe(`${"a".repeat(99)}\u{1F600}`);
    expect(cut("\u{1F600}\u{1F600}", 1)).toBe("\u{1F600}");
    expect(cut(42, 1)).toBe("4");
    // The old way, for contrast: half a character.
    expect(`${"a".repeat(99)}\u{1F600}`.slice(0, 100).endsWith("\uD83D")).toBe(true);
  });
});

describe("element names", () => {
  it("#28 data-oxy-click, then a normalised test id or id, else place among like siblings", () => {
    document.body.innerHTML =
      "<div class='pad grid'>" +
      Array.from({ length: 12 }, (_, i) => `<button class='key'>${i}</button>`).join("") +
      "</div>" +
      "<ul><li id='crew-item-98076-1-prepare'><button class='pass'>Pass</button></li></ul>" +
      "<section data-testid='row-3f2a9c1e-8b7d-4e2f-9a1c-5d6e7f8a9b0c'><b>x</b></section>" +
      "<p id='order-deadbeef0123cafe'><i>y</i></p>" +
      "<span id=':r5:' class='made' aria-label='Salmon: 36 °F'>t</span>" +
      "<button data-oxy-click='save-temp' id='x-12345'>Save</button>";
    const { describe: name } = clicks();
    const keys = document.querySelectorAll("button.key");
    expect(name(keys[0])).toBe("body>div.pad.grid>button.key:nth-of-type(1)");
    expect(name(keys[11])).toBe("body>div.pad.grid>button.key:nth-of-type(12)");
    expect(name(document.querySelector("li button") as Element)).toBe(
      "li#crew-item-*-1-prepare>button.pass"
    );
    expect(name(document.querySelector("section b") as Element)).toBe("section#row-*>b");
    expect(name(document.querySelector("p i") as Element)).toBe("p#order-*>i");
    expect(name(document.querySelector(".made") as Element)).toBe("html>body>span.made");
    expect(name(document.querySelector("[data-oxy-click]") as Element)).toBe("button#save-temp");
  });

  it("#28 more than 16 like siblings get no place; text never names an element", () => {
    document.body.innerHTML = `<ol>${"<li class='row' aria-label='Maria'>Maria</li>".repeat(17)}</ol>`;
    const named = clicks().describe(document.querySelectorAll("li")[3]);
    expect(named).toBe("body>ol>li.row");
    expect(named).not.toContain("Maria");
  });
});

describe("scrub", () => {
  it("#18 inside a mask only structural attributes stay; outside, nothing changes", () => {
    document.body.innerHTML =
      "<div class='cash' data-sid='1'><a data-sid='2'></a><button data-sid='3'></button>" +
      "<svg data-sid='4'><path data-sid='5'></path></svg></div>" +
      "<div data-sid='6'><button data-sid='7'></button></div>";
    const masked = { href: "tel:+15550100", class: "link", "data-oxy-field": "kept" };
    const button = {
      "aria-label": "9.96",
      title: "9.96",
      value: "9.96",
      "data-amount": "9.96",
      id: "b",
      rr_width: "10px"
    };
    const open = { "aria-label": "9.96", value: "9.96" };
    const snapshot = {
      type: 2,
      data: {
        node: el(1, "div", { class: "cash" }, [
          el(2, "a", masked),
          el(3, "button", button),
          el(4, "svg", { viewBox: "0 0 10 10" }, [
            el(5, "path", { d: "M0 0L10 10", "aria-hidden": "true" })
          ]),
          el(6, "div", {}, [el(7, "button", open)])
        ])
      }
    };
    privacyFor({ mask: [".cash"] }).scrub(snapshot);
    expect(masked).toEqual({ href: "tel:", class: "link", "data-oxy-field": "kept" });
    expect(button).toEqual({
      "aria-label": "",
      title: "",
      value: "",
      "data-amount": "",
      id: "b",
      rr_width: "10px"
    });
    const svgPath = (
      snapshot.data.node.childNodes[2] as { childNodes: { attributes: Record<string, string> }[] }
    ).childNodes[0].attributes;
    expect(svgPath).toEqual({ d: "M0 0L10 10", "aria-hidden": "" });
    expect(open).toEqual({ "aria-label": "9.96", value: "9.96" });
  });

  it("#18 a mutation inside a mask is blanked; a removed attribute stays removed", () => {
    document.body.innerHTML = "<div data-oxy-mask><b data-sid='1'></b></div><i data-sid='2'></i>";
    const inside = { "aria-label": "later", href: "/people/42", title: null };
    const outside = { "aria-label": "later" };
    const added = el(3, "span", { title: "added" });
    document
      .querySelector("[data-oxy-mask]")
      ?.insertAdjacentHTML("beforeend", "<span data-sid='3'></span>");
    const privacy = part<Privacy>(
      "privacy.js",
      "oxyReplayPrivacy"
    )({
      app: { insights: { replay: true } },
      record: { mirror: mirrorOf(document) }
    });
    privacy.scrub({
      type: 3,
      data: {
        source: 0,
        adds: [{ parentId: 1, nextId: null, node: added }],
        attributes: [
          { id: 1, attributes: inside },
          { id: 2, attributes: outside }
        ]
      }
    });
    expect(inside).toEqual({ "aria-label": "", href: "#", title: null });
    expect(outside).toEqual({ "aria-label": "later" });
    expect(added.attributes).toEqual({ title: "" });
  });

  it("#29 a radio's or checkbox's value is blanked anywhere; which is checked stays", () => {
    document.body.innerHTML =
      "<input type='radio' data-sid='1' value='Nathaniel'><input type='checkbox' data-sid='2'>" +
      "<input type='text' data-sid='3'>";
    const privacy = privacyFor();
    const radio = { type: "radio", value: "Nathaniel", checked: true };
    privacy.scrub({ type: 2, data: { node: el(1, "input", radio) } });
    expect(radio).toEqual({ type: "radio", value: "", checked: true });
    const change = { id: 2, attributes: { value: "CB-VALUE" } };
    privacy.scrub({ type: 3, data: { source: 0, adds: [], attributes: [change] } });
    expect(change.attributes.value).toBe("");
    const input = { source: 5, id: 2, text: "CB-VALUE", isChecked: true };
    privacy.scrub({ type: 3, data: input });
    expect(input).toEqual({ source: 5, id: 2, text: "", isChecked: true });
    const typed = { source: 5, id: 3, text: "***" };
    privacy.scrub({ type: 3, data: typed });
    expect(typed.text).toBe("***");
  });

  it("#29 rrweb masks every input by tag, and every contenteditable", () => {
    const options = privacyFor({ mask: [".cash"] }).options();
    expect(options.maskAllInputs).toBeUndefined();
    expect(options.maskInputOptions).toMatchObject({ input: true, textarea: true, select: true });
    expect(String(options.maskTextSelector)).toContain(
      '[contenteditable]:not([contenteditable="false"])'
    );
    expect(String(options.maskTextSelector)).toContain(".cash");
  });
});

// @vitest-environment jsdom
// @vitest-environment-options {"url": "https://app.test/customer-apps/o/store-ops/"}

/**
 * The in-app survey widget (`crates/custom-apps/api-serve/src/surveys/widget.js`),
 * run in jsdom. The widget does not check `isTrusted`, so a jsdom click is
 * what a tap is to it; everything here is its own logic, not layout.
 *
 * The widget draws inside a closed shadow root; the tests reach the card by
 * keeping the root `attachShadow` returns.
 *
 * `OXY_RECORDER_SRC=<dir>` runs these against another copy of
 * `crates/custom-apps/api-serve/src` (to show a case failing on the widget it
 * fixes), as `web-app/tests/recorder/harness.ts` does.
 */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const SRC =
  process.env.OXY_RECORDER_SRC || join(__dirname, "../../../crates/custom-apps/api-serve/src");
const WIDGET = readFileSync(join(SRC, "surveys/widget.js"), "utf8");
const BASE = "/customer-apps/o/store-ops/";

type Survey = Record<string, unknown>;
type Win = Window & { __OXY_APP__?: unknown; oxySurvey?: { open(id: string): void } };

const nps = (id: string): Survey => ({
  id,
  title: `Survey ${id}`,
  questions: [{ id: "q", type: "nps", prompt: "How likely?" }]
});

let roots: ShadowRoot[] = [];
let fetchMock: ReturnType<typeof vi.fn>;
const originalPush = history.pushState;
const originalReplace = history.replaceState;

function boot(surveys: Survey[], extra: Record<string, unknown> = {}) {
  (window as Win).__OXY_APP__ = {
    basePath: BASE,
    appId: "app-1",
    slug: "store-ops",
    insights: { surveys, ...extra }
  };
  // oxlint-disable-next-line typescript/no-implied-eval -- the widget is a served script, not a module: evaluating it is the test
  new Function(WIDGET)();
}

const posts = () =>
  fetchMock.mock.calls.map(([, init]) => JSON.parse((init as RequestInit).body as string));
const cards = () => document.querySelectorAll("[data-oxy-survey]");
const lastRoot = () => roots[roots.length - 1];

function press(root: ShadowRoot, label: string) {
  const button = Array.from(root.querySelectorAll("button")).find(
    (b) => b.getAttribute("aria-label") === label
  );
  if (!button) throw new Error(`no button "${label}"`);
  button.click();
}

beforeEach(() => {
  vi.useFakeTimers();
  roots = [];
  const attach = Element.prototype.attachShadow;
  vi.spyOn(Element.prototype, "attachShadow").mockImplementation(function (
    this: Element,
    init: ShadowRootInit
  ) {
    const root = attach.call(this, init);
    roots.push(root);
    return root;
  });
  fetchMock = vi.fn(() => Promise.resolve(new Response(null, { status: 204 })));
  vi.stubGlobal("fetch", fetchMock);
  localStorage.clear();
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  for (const el of Array.from(cards())) el.remove();
  delete (window as Win).oxySurvey;
  delete (window as Win).__OXY_APP__;
  history.pushState = originalPush;
  history.replaceState = originalReplace;
  originalReplace.call(history, {}, "", BASE);
});

describe("survey widget", () => {
  it("#22 closing the thank-you card sends nothing more", () => {
    boot([nps("ease")]);
    (window as Win).oxySurvey?.open("ease");
    press(lastRoot(), "9");
    expect(posts()).toHaveLength(1);
    expect(posts()[0]).toMatchObject({ survey: "ease", answers: { q: 9 }, dismissed: false });
    press(lastRoot(), "Not now");
    vi.advanceTimersByTime(2000);
    expect(posts()).toHaveLength(1);
    expect(cards()).toHaveLength(0);
  });

  it("#22 control: closing a card before answering is one dismissal", () => {
    boot([nps("ease")]);
    (window as Win).oxySurvey?.open("ease");
    press(lastRoot(), "Not now");
    expect(posts()).toEqual([expect.objectContaining({ survey: "ease", dismissed: true })]);
  });

  it("#22 a finished card's timer cannot let a second card stack on a third", () => {
    boot([nps("a"), nps("b"), nps("c")]);
    const api = (window as Win).oxySurvey;
    api?.open("a");
    press(lastRoot(), "9");
    press(lastRoot(), "Not now");
    api?.open("b");
    expect(cards()).toHaveLength(1);
    vi.advanceTimersByTime(2000);
    api?.open("c");
    expect(cards()).toHaveLength(1);
    expect(cards()[0].getAttribute("data-oxy-survey")).toBe("b");
  });

  it("#43 on an org subdomain the answer's screen drops /a/<slug>/", () => {
    originalReplace.call(history, {}, "", "/a/store-ops/?module=tasks&x=1");
    boot([nps("ease")], { screenParams: ["module"] });
    (window as Win).oxySurvey?.open("ease");
    press(lastRoot(), "9");
    expect(posts()[0].path).toBe("/?module=tasks");
  });

  it("#43 control: under the app's base the screen is the path under it", () => {
    originalReplace.call(history, {}, "", `${BASE}waste?module=log`);
    boot([nps("ease")], { screenParams: ["module"] });
    (window as Win).oxySurvey?.open("ease");
    press(lastRoot(), "9");
    expect(posts()[0].path).toBe("/waste?module=log");
  });
});

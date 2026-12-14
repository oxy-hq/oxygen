// @vitest-environment jsdom
//
// "Send feedback" in the shell: the survey a build marks `menu` in `insights.surveys` is offered
// at the foot of the rail and in the phone's nav sheet, and a pick asks the platform's survey
// widget to open it (`window.oxySurvey.open`). No menu survey, no entry. Mounted for real inside
// `<OxyShell>` against a fake shell-context, like the rail's own tests.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { click, mount, type Page, servePage, settle } from "../custom-app/notifications.harness";
import { NAV_SHEET_QUERY } from "./NavSheet";
import { OxyShell } from "./OxyShell";
import type { ShellContextData } from "./shellContext";

const SHELL_CONTEXT: ShellContextData = {
  workspace: { id: "ws-1", name: "Default" },
  org: { id: "org-1", slug: "acme", name: "Poke House" },
  logo_url: null,
  apps: [{ id: "app-1", name: "Bookings", slug: "bookings", url: "/customer-apps/acme/bookings/" }],
  links: { home: "/", threads: "/threads" },
  user: null
};

let page: Page | undefined;
const $ = (sel: string) => document.querySelector(sel);

async function render(): Promise<Page> {
  const fetcher = (async () =>
    new Response(JSON.stringify(SHELL_CONTEXT), { status: 200 })) as unknown as typeof fetch;
  page = await mount(<OxyShell>app body</OxyShell>, fetcher);
  await settle();
  return page;
}

/** The build's injected surveys, as the server writes them into `__OXY_APP__.insights`. */
function serveSurveys(surveys: { id: string; title?: string; menu?: boolean }[]) {
  if (window.__OXY_APP__) window.__OXY_APP__.insights = { replay: true, surveys };
}

function stubNarrow(narrow: boolean) {
  vi.stubGlobal("matchMedia", (q: string) => ({
    matches: q === NAV_SHEET_QUERY && narrow,
    media: q,
    addEventListener: () => {},
    removeEventListener: () => {}
  }));
}

beforeEach(() => {
  vi.useFakeTimers();
  servePage();
});

afterEach(async () => {
  await page?.unmount();
  page = undefined;
  window.oxySurvey = undefined;
  localStorage.clear();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("Send feedback", () => {
  it("is not in the rail when the build offers no survey from the menu", async () => {
    serveSurveys([{ id: "nps" }]);
    await render();
    expect($('[data-testid="shell-rail"]')).not.toBeNull();
    expect($('[data-testid="rail-feedback"]')).toBeNull();
  });

  it("sits at the foot of the rail and opens the menu survey every time it is picked", async () => {
    serveSurveys([{ id: "nps" }, { id: "feedback", menu: true }]);
    const open = vi.fn();
    window.oxySurvey = { show: vi.fn(), open };
    await render();
    const entry = $('[data-testid="rail-feedback"]');
    expect(entry?.getAttribute("aria-label")).toBe("Send feedback");
    expect(entry?.closest(".oxy-rail__footer")).not.toBeNull();
    await click(entry);
    await click(entry);
    expect(open).toHaveBeenCalledTimes(2);
    expect(open).toHaveBeenCalledWith("feedback");
  });

  it("takes the survey's title as its name", async () => {
    serveSurveys([{ id: "report", title: "Report a problem", menu: true }]);
    await render();
    expect($('[data-testid="rail-feedback"]')?.getAttribute("aria-label")).toBe("Report a problem");
  });

  it("is a row in the phone's nav sheet, which closes as the survey opens", async () => {
    stubNarrow(true);
    serveSurveys([{ id: "feedback", menu: true }]);
    const open = vi.fn();
    window.oxySurvey = { show: vi.fn(), open };
    await render();
    await click($('[data-testid="nav-sheet-trigger"]'));
    const row = $('[data-testid="nav-sheet-rail-feedback"]');
    expect(row?.textContent).toContain("Send feedback");
    await click(row);
    expect(open).toHaveBeenCalledWith("feedback");
    expect($('[data-testid="nav-sheet"]')).toBeNull();
  });

  it("does nothing, and throws nothing, before the survey widget has loaded", async () => {
    serveSurveys([{ id: "feedback", menu: true }]);
    await render();
    await click($('[data-testid="rail-feedback"]'));
    expect($('[data-testid="rail-feedback"]')).not.toBeNull();
  });
});

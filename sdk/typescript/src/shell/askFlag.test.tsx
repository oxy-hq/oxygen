// @vitest-environment jsdom
//
// Ask Oxygen in `<OxyShell>` is behind the org's `app_shell_ask` flag, which
// shell-context carries as `ask_enabled` (2.37.0). Off or absent (a server older
// than the field), the shell is 2.34.0's: no top-bar button, no ⌘K / Ctrl+K, no
// dock, even for an app whose manifest binds an agent, and the shortcut is the
// app's. On, and only for an app that binds an agent, the button and ⌘K open the
// dock, as before 2.34.0. The rail has no Chat entry either way. Mounted for real
// against a fake shell-context.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { click, mount, type Page, servePage, settle } from "../custom-app/notifications.harness";
import { OxyShell } from "./OxyShell";
import type { ShellContextData } from "./shellContext";

const SHELL_CONTEXT: ShellContextData = {
  workspace: { id: "ws-1", name: "Default" },
  org: { id: "org-1", slug: "acme", name: "Poke House" },
  logo_url: null,
  apps: [
    {
      id: "app-1",
      name: "Bookings",
      slug: "bookings",
      url: "/customer-apps/acme/bookings/",
      // The app this page is (servePage's slug) binds an agent.
      default_agent: "agents/ask.agentic.yml"
    },
    {
      id: "app-2",
      name: "Command Center",
      slug: "command-center",
      url: "/customer-apps/acme/cc/",
      icon_url: "/customer-apps/acme/cc/icon.svg"
    },
    {
      id: "app-3",
      name: "Catering Orders",
      slug: "catering-orders",
      url: "/customer-apps/acme/co/"
    }
  ],
  links: { home: "/", threads: "/threads" },
  user: null
};

/** The shell-context answer `context` at its URL; anything else (the dock's
 *  thread history) an empty list. */
function serve(context: ShellContextData): typeof fetch {
  return (async (input: string | URL) => {
    const url = typeof input === "string" ? input : input.href;
    const body = url.includes("/shell-context") ? context : [];
    return new Response(JSON.stringify(body), { status: 200 });
  }) as unknown as typeof fetch;
}

/** This app (`bookings`) without its agent. */
const NO_AGENT: ShellContextData = {
  ...SHELL_CONTEXT,
  apps: SHELL_CONTEXT.apps.map((app) =>
    app.slug === "bookings" ? { ...app, default_agent: undefined } : app
  )
};

let page: Page | undefined;

beforeEach(() => {
  vi.useFakeTimers();
  servePage();
  // jsdom has no `scrollTo`; the dock's stick-to-bottom effect calls it.
  Element.prototype.scrollTo = () => {};
});

afterEach(async () => {
  await page?.unmount();
  page = undefined;
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const $ = (sel: string) => document.querySelector(sel);
const dock = () => $(".oxy-askdock");
const dockOpen = () => !!dock() && !dock()?.classList.contains("oxy-askdock--closed");

/** Press ⌘K (or Ctrl+K) on the window; whether the shell took it. */
async function pressK(mod: "metaKey" | "ctrlKey" = "metaKey"): Promise<boolean> {
  const key = new KeyboardEvent("keydown", { key: "k", [mod]: true, cancelable: true });
  window.dispatchEvent(key);
  await settle();
  return key.defaultPrevented;
}

async function shell(context: ShellContextData, askHotkey?: boolean) {
  page = await mount(<OxyShell askHotkey={askHotkey}>app body</OxyShell>, serve(context));
  await settle();
}

describe("OxyShell's Ask, behind the org's app_shell_ask flag", () => {
  for (const [name, context] of [
    ["absent (an older server)", SHELL_CONTEXT],
    ["off", { ...SHELL_CONTEXT, ask_enabled: false }]
  ] as const) {
    it(`with the flag ${name}, draws no Ask button, no Chat entry and no dock, and leaves ⌘K alone`, async () => {
      await shell(context);

      expect($('[data-testid="rail-hq"]')).not.toBeNull();
      expect($('[data-testid="ask-oxygen-button"]')).toBeNull();
      expect($('[data-testid="rail-chat"]')).toBeNull();
      expect(dock()).toBeNull();

      expect(await pressK()).toBe(false);
      expect(await pressK("ctrlKey")).toBe(false);
      expect(dock()).toBeNull();
    });
  }

  it("with the flag on and an agent bound, the button opens the dock and closes it again", async () => {
    await shell({ ...SHELL_CONTEXT, ask_enabled: true });

    const button = $('[data-testid="ask-oxygen-button"]');
    expect(button?.textContent).toContain("Ask Oxygen");
    expect($('[data-testid="rail-chat"]')).toBeNull();
    // Mounted, shut: its transcript survives a close.
    expect(dock()).not.toBeNull();
    expect(dockOpen()).toBe(false);

    await click(button);
    expect(dockOpen()).toBe(true);
    expect(button?.classList.contains("oxy-askbtn--open")).toBe(true);

    await click(button);
    expect(dockOpen()).toBe(false);
  });

  it("with the flag on and an agent bound, ⌘K and Ctrl+K toggle the dock", async () => {
    await shell({ ...SHELL_CONTEXT, ask_enabled: true });

    expect(await pressK()).toBe(true);
    expect(dockOpen()).toBe(true);
    expect(await pressK("ctrlKey")).toBe(true);
    expect(dockOpen()).toBe(false);
  });

  it("with askHotkey false, leaves ⌘K to the app but keeps the button", async () => {
    await shell({ ...SHELL_CONTEXT, ask_enabled: true }, false);

    expect(await pressK()).toBe(false);
    expect(dockOpen()).toBe(false);
    await click($('[data-testid="ask-oxygen-button"]'));
    expect(dockOpen()).toBe(true);
  });

  it("with the flag on but no agent bound, draws no Ask and leaves ⌘K alone", async () => {
    await shell({ ...NO_AGENT, ask_enabled: true });

    expect($('[data-testid="ask-oxygen-button"]')).toBeNull();
    expect(dock()).toBeNull();
    expect(await pressK()).toBe(false);
    expect(dock()).toBeNull();
  });
});

describe("OxyShell's rail, like Oxygen's own", () => {
  it("draws an app as its mark in the row's colour, never its coloured icon", async () => {
    await shell(SHELL_CONTEXT);
    const entry = $('[data-testid="rail-app-command-center"]');
    expect(entry?.querySelector("img")).toBeNull();
    expect(entry?.querySelector("[data-glyph]")).not.toBeNull();
  });

  it("draws an app with no icon as its two-letter monogram, as Oxygen's rail does", async () => {
    await shell(SHELL_CONTEXT);
    const letters = $('[data-testid="rail-app-catering-orders"] .oxy-rail__item-letter');
    expect(letters?.textContent).toBe("CO");
  });
});

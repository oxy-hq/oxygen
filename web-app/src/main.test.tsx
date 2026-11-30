// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act } from "react";
import { describe, expect, it, vi } from "vitest";

/**
 * The design system's scope is set twice, and nowhere else: on `<body>`, so a portalled
 * dialog, sheet or tooltip is inside it, and on `#app-root`, which also carries `.dark` and
 * so needs the scope beside it to outrank dark.css's `.dark` tokens. No component adds the
 * class again, so losing either one drops the look from the whole app.
 */

vi.mock("./App.tsx", () => ({ default: () => <main data-testid='app' /> }));
vi.mock("./sentry", () => ({ initSentry: () => {} }));

describe("the design system's scope", () => {
  it("is on <body> in index.html", () => {
    const html = readFileSync(resolve(import.meta.dirname, "../index.html"), "utf8");
    expect(html).toMatch(/<body class="design-reference">/);
  });

  it("is on #app-root in either mode, beside .dark in dark mode", async () => {
    document.body.innerHTML = "<div id='root'></div>";
    const { default: useTheme } = await import("./stores/useTheme");
    await act(async () => {
      await import("./main");
    });
    const root = document.getElementById("app-root");
    expect(root?.classList.contains("design-reference")).toBe(true);

    await act(async () => useTheme.setState({ theme: "dark" }));
    expect([...(root?.classList ?? [])]).toEqual(
      expect.arrayContaining(["design-reference", "dark"])
    );
    await act(async () => useTheme.setState({ theme: "light" }));
    expect(root?.classList.contains("dark")).toBe(false);
    expect(root?.classList.contains("design-reference")).toBe(true);
  });
});

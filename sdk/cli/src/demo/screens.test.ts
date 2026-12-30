import { describe, expect, it } from "vitest";
import type { LocalApp } from "../local-app/app.js";
import { Screens, screenAt } from "./screens.js";

const ROOT = "http://127.0.0.1:4000/customer-apps/corner-shop/order-plan/";

describe("a link of the app", () => {
  it.each([
    [ROOT, ""],
    [ROOT.slice(0, -1), ""],
    [`${ROOT}orders/`, "orders"],
    [`${ROOT}orders?store=2#top`, "orders?store=2"],
    [`${ROOT}orders#/stock`, "#/stock"],
    [`${ROOT}assets`, "assets"],
    [`${ROOT}assets/main-1.js`, undefined],
    [`${ROOT}fn/save`, undefined],
    [`${ROOT}orders.csv`, undefined],
    ["https://example.com/orders", undefined]
  ])("`%s` names the screen `%s`", (link, path) => {
    expect(screenAt(link, ROOT)).toBe(path);
  });
});

describe("the screens that are opened", () => {
  /** In their order, when each one links to `links`. */
  const opened = (links: string[], named?: string[]) => {
    const screens = new Screens({
      manifest: { checks: { screens: named } }
    } as unknown as LocalApp);
    const paths: string[] = [];
    for (let path = screens.next(); path !== undefined; path = screens.next()) {
      paths.push(path);
      screens.add(
        links.map((link) => ROOT + link),
        ROOT
      );
    }
    return { paths, left: [...screens.left] };
  };

  it("are the root, those the manifest names, and those that are linked to, each once", () => {
    const { paths } = opened(["orders", "plan", "orders", ""], ["/", "/plan"]);
    expect(paths).toEqual(["", "plan", "orders"]);
  });

  it("are two of those that differ only in a number, and the others are left", () => {
    expect(opened(["orders/1", "orders/2", "orders/3", "stores?id=7", "orders/3"])).toEqual({
      paths: ["", "orders/1", "stores?id=7", "orders/2"],
      left: ["orders/3"]
    });
  });

  it("come in turn: the nearest to the root, one of each kind before a second, numbers last", () => {
    const links = ["orders/1", "orders/2", "stores/7", "orders/1/lines", "orders/late", "settings"];
    expect(opened(links).paths).toEqual([
      ...["", "settings", "orders/late", "orders/1", "stores/7", "orders/2", "orders/1/lines"]
    ]);
  });

  it("are not opened for ever", () => {
    const names = Array.from({ length: 40 }, (_, i) => "x".repeat(i + 1));
    const { paths, left } = opened(names);
    expect([paths.length, left.length]).toEqual([24, 17]);
  });
});

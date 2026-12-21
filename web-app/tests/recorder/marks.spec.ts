import { expect, test } from "@playwright/test";
import { drain, openApp } from "./harness";

// What the app says about the session (`oxy-tags`), forms finished without a
// submit (`formDone`), and screens on an org subdomain.

test("#10 formDone marks a form finished, named or by the field last filled", async ({ page }) => {
  const rec = await openApp(page, {
    body:
      "<div data-oxy-form='waste'><input id='qty' aria-label='Quantity'></div>" +
      "<form data-oxy-form='checkout' onsubmit='event.preventDefault()'><input id='card' name='card'></form>" +
      "<p id='out'>x</p>"
  });
  await page.click("#qty");
  await page.keyboard.type("3");
  await page.evaluate("window.oxyReplay.formDone('waste-entry')");
  await page.click("#card");
  await page.keyboard.type("1");
  await page.evaluate("window.oxyReplay.formDone()");
  await drain(rec);
  expect(rec.customs("oxy-form")).toEqual([
    { tag: "oxy-form", path: "/", form: "waste-entry", done: 1 },
    { tag: "oxy-form", path: "/", form: "checkout", done: 1 }
  ]);
  // The visit to each field ended with it, before the form.
  const fields = rec.customs("oxy-field").map((f) => f.field);
  expect(fields).toEqual(["Quantity", "card"]);
});

test("#30 each oxy-tags event keeps the tags it was sent with", async ({ page }) => {
  const rec = await openApp(page, { body: "<p>x</p>" });
  await page.evaluate(`
    window.oxyReplay.tag({ mode: "crew" });
    window.oxyReplay.tag({ mode: "desk", signIn: "account" });
  `);
  await drain(rec);
  expect(rec.customs("oxy-tags").map((t) => t.tags)).toEqual([
    { mode: "crew" },
    { mode: "desk", signIn: "account" }
  ]);
});

test("#43 on an org subdomain a screen drops /a/<slug>/", async ({ page }) => {
  const rec = await openApp(page, {
    insights: { replay: true, screenParams: ["module"] },
    path: "/a/a/?module=tasks",
    body: "<button id='b'>b</button><div style='height:3000px'></div>"
  });
  await page.click("#b");
  await page.evaluate(`history.pushState({}, "", "/a/a/?module=waste")`);
  await drain(rec);
  expect(rec.customs("oxy-click")[0].path).toBe("/?module=tasks");
  expect(rec.customs("oxy-nav")).toEqual([{ tag: "oxy-nav", path: "/?module=waste" }]);
  expect(rec.customs("oxy-scroll")[0].path).toBe("/?module=tasks");
});

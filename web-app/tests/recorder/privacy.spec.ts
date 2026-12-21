import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { drain, openApp, sentText } from "./harness";

// What must never leave the device. Every case plants a value and looks for it
// in everything the recorder sent; a value planted outside the mask, which
// must arrive, shows the search can find one.

test("#29 no input value leaves the page, whatever the input; checked state stays", async ({
  page
}) => {
  const rec = await openApp(page, {
    body:
      "<div id='ed' contenteditable='true'></div>" +
      "<input id='t' type='text'><textarea id='ta'></textarea><input id='f' type='file'>" +
      "<label><input type='radio' name='who' value='RADIO-VALUE-Nathaniel'>N</label>" +
      "<label><input type='checkbox' id='cb' value='CB-VALUE'>C</label>" +
      "<input type='hidden' id='h' value='HIDDEN-VALUE-1'>" +
      "<select id='s'><option value=''>-</option><option value='opt-b'>B</option></select>" +
      "<p>VISIBLE-CONTROL</p><button id='out'>out</button>"
  });
  await page.click("#ed");
  await page.keyboard.type("TYPED-IN-EDITOR");
  await page.click("#t");
  await page.keyboard.type("TYPED-IN-TEXT");
  await page.click("#ta");
  await page.keyboard.type("TYPED-IN-TEXTAREA");
  const dir = mkdtempSync(join(tmpdir(), "recorder-"));
  const file = join(dir, "FILE-Ashley-Rose-I9.pdf");
  writeFileSync(file, "x");
  await page.setInputFiles("#f", file);
  await page.check("input[type=radio]");
  await page.check("#cb");
  await page.selectOption("#s", "opt-b");
  await page.evaluate(`
    const h = document.getElementById("h");
    h.value = "HIDDEN-SET-LATER";
    h.setAttribute("value", "HIDDEN-ATTR-LATER");
    document.getElementById("cb").setAttribute("value", "CB-ATTR-LATER");
  `);
  await page.click("#out");
  await page.waitForTimeout(300);
  await drain(rec);
  const text = sentText(rec);
  expect(text).toContain("VISIBLE-CONTROL");
  for (const planted of [
    "TYPED-IN-EDITOR",
    "TYPED-IN-TEXT",
    "TYPED-IN-TEXTAREA",
    "FILE-Ashley-Rose-I9",
    "RADIO-VALUE-Nathaniel",
    "CB-VALUE",
    "CB-ATTR-LATER",
    "HIDDEN-VALUE-1",
    "HIDDEN-SET-LATER",
    "HIDDEN-ATTR-LATER"
  ]) {
    expect(text, planted).not.toContain(planted);
  }
  // The select's choice is masked; which radio and checkbox are checked is not.
  const inputs = rec.events().filter((e) => e.type === 3 && e.data.source === 5);
  expect(inputs.some((e) => e.data.text === "opt-b")).toBe(false);
  expect(inputs.some((e) => e.data.isChecked === true)).toBe(true);
});

const ATTRS = (p: string) =>
  `<a href='tel:+1555${p}TEL'>call</a><a href='mailto:${p}MAIL@example.com'>mail</a>` +
  `<a href='/people/${p}PATH'>path</a>` +
  `<button value='${p}BTNVAL' aria-label='${p}ARIA' title='${p}TITLE' data-amount='${p}DATA'>x</button>` +
  `<div role='progressbar' aria-valuenow='31.4159${p.length}' aria-roledescription='${p}ROLEDESC'></div>` +
  `<img alt='${p}ALT' src='/img/${p}SRC.png' width='10' height='10'>` +
  `<iframe src='https://maps.other.test/embed?q=${p}IFRAME' width='10' height='10'></iframe>` +
  `<div class='avatar' style='width: 4px; background-image: url("/avatars/${p}STYLE.jpg")'></div>`;

test("#18 inside a mask only structural attributes survive; outside, all do", async ({ page }) => {
  const rec = await openApp(page, {
    insights: { replay: true, mask: [".cash"] },
    body:
      `<div class='cash' id='masked'>${ATTRS("MASKED")}` +
      "<svg viewBox='0 0 10 10' width='10' height='10'><path d='M0 0L10 10'/></svg></div>" +
      `<div id='open'>${ATTRS("OPEN")}</div>`
  });
  await page.evaluate(`
    document.querySelector("#masked button").setAttribute("aria-label", "MASKED-LATER");
    const added = document.createElement("span");
    added.title = "MASKED-ADDED";
    document.getElementById("masked").appendChild(added);
    document.querySelector("#open button").setAttribute("aria-label", "OPEN-LATER");
    document.querySelector("#masked .avatar").style.backgroundImage = "url(/avatars/MASKED-STYLE-LATER.jpg)";
  `);
  await page.waitForTimeout(200);
  await drain(rec);
  const text = sentText(rec);
  for (const kind of [
    "TEL",
    "MAIL",
    "PATH",
    "BTNVAL",
    "ARIA",
    "TITLE",
    "DATA",
    "ROLEDESC",
    "ALT",
    "SRC",
    "IFRAME",
    "STYLE"
  ]) {
    expect(text, `OPEN${kind}`).toContain(`OPEN${kind}`);
    expect(text, `MASKED${kind}`).not.toContain(`MASKED${kind}`);
  }
  expect(text).toContain("31.41594");
  expect(text).not.toContain("31.41596");
  expect(text).toContain("OPEN-LATER");
  expect(text).not.toContain("MASKED-LATER");
  expect(text).not.toContain("MASKED-ADDED");
  expect(text).not.toContain("MASKED-STYLE-LATER");
  // A link and an embedded frame keep their scheme, a style its layout, and an icon its
  // drawing.
  expect(text).toContain('"href":"tel:"');
  expect(text).toContain('"rr_src":"https:"');
  expect(text).toContain("width: 4px");
  expect(text).toContain("M0 0L10 10");
});

test("#16 a field's name never carries what was typed, masked or blocked", async ({ page }) => {
  const rec = await openApp(page, {
    insights: { replay: true, block: [".signature"] },
    body:
      "<label>What you saw <textarea id='saw'></textarea></label>" +
      "<div data-oxy-mask><label>SECRET-LABEL <input id='cust-input'></label>" +
      "<input id='masked-aria' aria-label='SECRET-ARIA'></div>" +
      "<div class='signature'><input id='sig' aria-label='BLOCKED-NAME'></div>" +
      "<input id='qty' aria-label='Quantity'><button id='out'>out</button>"
  });
  for (const id of ["#saw", "#cust-input", "#masked-aria", "#sig", "#qty"]) {
    await page.click(id);
    await page.keyboard.type("x");
    if (id === "#saw") {
      // What React does with a controlled textarea: its text is the value.
      await page.evaluate(`document.getElementById("saw").textContent = "Maria cut her hand"`);
    }
    await page.click("#out");
  }
  await drain(rec);
  const names = rec.customs("oxy-field").map((f) => String(f.field));
  expect(names).toEqual(["What you saw", "cust-input", "masked-aria", "Quantity"]);
  const text = JSON.stringify(rec.customs("oxy-field"));
  for (const leaked of ["Maria", "SECRET", "BLOCKED"]) expect(text).not.toContain(leaked);
});

test("#40 a cut never splits a character, and the recording goes on", async ({ page }) => {
  const rec = await openApp(page, {
    body: "<button id='b' onclick=\"this.textContent+='!'\">b</button>"
  });
  await page.evaluate(`window.oxyReplay.tag({ note: "${"a".repeat(99)}\u{1F600}" })`);
  await drain(rec);
  await page.click("#b");
  await page.evaluate("window.oxyReplay.tag({ after: 'yes' })");
  await drain(rec);
  expect(rec.posts.every((c) => c.status !== 400)).toBe(true);
  const tags = rec.customs("oxy-tags").map((t) => t.tags as Record<string, string>);
  expect(tags[0].note).toBe(`${"a".repeat(99)}\u{1F600}`);
  expect(tags[1].after).toBe("yes");
});

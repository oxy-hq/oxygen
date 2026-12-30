import { describe, expect, it } from "vitest";
import { cardsOf, tableOf, textAt } from "./made-up-screen.js";
import { type MadeUpApp, type MadeUpScreen, walked } from "./made-up-walk.js";
import { isSame, sameScreens, summaryOf } from "./summary.js";
import type { ScreenWalk } from "./walk.js";

const orders = (...quantities: string[]) =>
  tableOf(quantities.map((quantity, at) => ({ Item: `CS-100${at}`, "Order qty": quantity })));

const app = (views: MadeUpScreen["views"], more: Partial<MadeUpScreen> = {}): MadeUpApp => ({
  "": { views, ...more }
});

/** All that differs on a screen, each with the view it was found in. */
const found = (screen: ScreenWalk | undefined): string[] =>
  (screen?.found ?? [])
    .filter(({ way }) => way !== "same")
    .map(({ view, before, after }) => `${view}: ${before} → ${after}`);

describe("walking through both versions", () => {
  it("looks behind every switch, and pictures what differs while it is shown", async () => {
    const [all, usa] = [orders("300", "240"), orders("90")];
    const { screens, now } = await walked(
      app({ All: all, China: orders("1,512"), USA: usa }),
      app({ All: all, China: orders("1,308"), USA: usa })
    );
    expect(screens[0]?.seen).toEqual(["", "China", "USA"]);
    expect(found(screens[0])).toEqual(["China: 1,512 → 1,308"]);
    expect(screens[0]?.views.map(({ label }) => label)).toEqual(["China"]);
    expect(now).toEqual(["open ", "press China", "picture China", "press USA"]);
  });

  it("says a number once, wherever its row or its card is in the other views", async () => {
    const view = (quantity: string, units: string, ...others: string[]) => [
      ...tableOf([
        ...others.map((Item) => ({ Status: "Covered", Item, Qty: "12" })),
        { Status: "Late", Item: "CS-7", Qty: quantity }
      ]),
      ...cardsOf([...others.map((item) => [[item], ["Units", "40"]]), [["CS-7"], ["Units", units]]])
    ];
    // With two rows left, their states tell them apart as well as the items do.
    const version = (...now: [quantity: string, units: string]) =>
      app({ All: view(...now, "CS-1", "CS-2", "CS-3"), Late: view(...now, "CS-1") });
    const { screens } = await walked(version("300", "18"), version("250", "21"));
    expect(found(screens[0])).toEqual([": 300 → 250", ": 18 → 21"]);
    // A phone says it again, and has its pictures of it.
    expect(screens[0]?.views.map(({ label }) => label)).toEqual(["", "On a phone"]);
  });

  it("opens a view again before it believes what only one version has in it", async () => {
    const views = { All: orders("300"), China: orders("90") };
    const more = { ...views, China: [...orders("90"), textAt("main0>p1", "2 suppliers", 400)] };
    const { screens, now } = await walked(app(views), app(more));
    expect(found(screens[0])).toEqual(["China:  → 2 suppliers"]);
    expect(now.slice(1, 4)).toEqual(["press China", "open ", "press China"]);
    // What was not drawn yet when it was read the first time is no change.
    const list = orders("300", "240");
    const late = await walked(app({ "": list }), app({ "": list }, { atFirst: orders("300") }));
    expect(found(late.screens[0])).toEqual([]);
  });

  it("opens every screen, and shows one that only the new version has", async () => {
    const plan = (links: Record<string, string>) => ({ views: { "": orders("300") }, links });
    const notes = { views: { "": [textAt("main0>p0", "12 notes")] } };
    const { screens, alone } = await walked(
      { "": plan({ notes: "Notes" }), notes },
      {
        "": plan({ notes: "Notes", suppliers: "Suppliers" }),
        notes,
        suppliers: { views: { "": orders("7", "9") }, stops: ["no supplier 7"] }
      }
    );
    expect(screens.map(({ label }) => label)).toEqual(["Order plan", "Notes"]);
    expect(alone).toMatchObject([{ label: "Suppliers", version: 1, stops: ["no supplier 7"] }]);
    // The old version has it, too, and no link to it.
    const both = { "": plan({}), suppliers: { views: { "": orders("7", "9") } } };
    const linked = { ...both, "": plan({ suppliers: "Suppliers" }) };
    const walk = await walked(both, linked);
    expect(walk.screens.map(({ label }) => label)).toEqual(["Order plan", "Suppliers"]);
    expect(walk.alone).toEqual([]);
  });

  it("calls nothing gone that is on another screen or behind a tab now", async () => {
    const [list, note] = [orders("300"), textAt("main0>p1", "Price agreed for a quarter", 400)];
    const links = { notes: "Notes" };
    const before = { "": { views: { "": [...list, note] }, links }, notes: { views: { "": [] } } };
    const elsewhere = { "": { views: { "": list }, links }, notes: { views: { "": [note] } } };
    const behind = { ...before, "": { views: { Orders: list, "The fine print": [note] }, links } };
    for (const after of [elsewhere, behind]) {
      const { screens, moved } = await walked(before, after);
      expect(screens.map(found)).toEqual([[], []]);
      expect([...moved]).toEqual([[note.text, "at another place"]]);
      expect([...(await walked(after, before)).moved]).toEqual([...moved]);
    }
    // Nor does it differ on the screens after it.
    const onBoth = { ...before, notes: { views: { "": [note] } } };
    const { screens } = await walked(onBoth, { ...behind, notes: { views: { "": [] } } });
    expect(screens.map(({ around }) => around)).toEqual([[], []]);
  });

  it("takes no menu that lies over a view for another place, nor the first screen at an address that is not there", async () => {
    const list = (more: Record<string, string>) => tableOf([{ Item: "CS-1", ...more }]);
    const legend = textAt("aside0>p0", "Cost", 900);
    const [full, less] = [
      [...list({ Cost: "12 in" }), legend],
      [...list({}), legend]
    ];
    const menu = app({ All: full, China: less, "Look: light": less });
    const { screens } = await walked(app({ All: full, China: full }), menu);
    expect(found(screens[0])).toContain("China: Cost → ");
    const [plan, note] = [orders("300"), textAt("main0>p1", "Price agreed for a quarter", 400)];
    const old = { views: { "": [...plan, note] } };
    const terms = {
      "": { views: { "": plan }, links: { terms: "Terms" } },
      terms: { views: { "": [note, textAt("main0>p2", "Signed in March")] } }
    };
    const { moved } = await walked({ "": old, terms: old }, terms);
    expect([...moved]).toEqual([[note.text, "at another place"]]);
  });

  it("calls a column new although a card had its name, and not gone when a card has it now", async () => {
    const list = (more: Record<string, string>) => tableOf([{ Item: "CS-1", ...more }]);
    const column = app({ "": list({ Packs: "12" }) });
    const card = app({ "": [...list({}), textAt("aside0>p0", "Packs", 900)] });
    const { screens, moved } = await walked(card, column);
    expect([found(screens[0]), moved.size]).toEqual([[":  → Packs"], 0]);
    expect(found((await walked(column, card)).screens[0])).toEqual([]);
  });

  it("holds no list's count against another's, when the list is behind a tab now", async () => {
    const [list, title] = [orders("300"), textAt("main0>h0", "17 items", 300)];
    const card = textAt("aside0>p0", "6 items", 300);
    const links = { more: "More" };
    const more = { views: { "": [textAt("nav0>a0", "All"), title] } };
    const before = { "": { views: { "": [...list, title] }, links }, more };
    const behind = { "": { views: { "": [...list, card], All: [...list, title] }, links }, more };
    const tabs = { "": { views: { "": [...list, title], All: [...list, title] }, links }, more };
    expect(found((await walked(tabs, behind)).screens[0])).toEqual([
      ": 17 items → ",
      ":  → 6 items"
    ]);
    // It has moved where the page says it nowhere any more.
    const fewer = { ...before, "": { views: { "": [...list, card] }, links } };
    expect(found((await walked(before, fewer)).screens[0])).toEqual([": 17 items → 6 items"]);
  });

  it("says that a mark left some of the rows, though others have it", async () => {
    const list = (...marks: string[]) =>
      app({ "": tableOf(marks.map((Mark, at) => ({ Item: `CS-${at}`, Mark }))) });
    const { screens, moved } = await walked(list("Late", "Late", "Fine"), list("", "Late", "Fine"));
    expect([found(screens[0]), moved.size]).toEqual([[": Late → "], 0]);
    // Beside the name of its row it is at another place, and not gone.
    const beside = tableOf([{ Item: "CS-0", Mark: "" }]);
    const now = app({
      "": [...beside, { ...textAt("main0>i9", "Late"), row: beside[0]?.row ?? "" }]
    });
    expect(found((await walked(list("Late"), now)).screens[0])).toEqual([]);
  });

  it("says that a row left a list, though a phone or another view still has it", async () => {
    const [open, all] = [orders("300", "240", "90"), orders("300", "240", "90", "12")];
    const [before, after] = [
      app({ Open: open, All: all }),
      app({ Open: orders("300", "240"), All: all })
    ];
    const { screens, moved } = await walked(before, after, [before, before]);
    expect([found(screens[0]), moved.size]).toEqual([[": CS-1002 → "], 0]);
    // On a phone it is said of the first view: nobody looks behind a tab there.
    const phone = await walked(before, before, [before, after]);
    expect(found(phone.screens[0])).toEqual(["On a phone: CS-1002 → "]);
    expect(phone.screens.map(summaryOf)[0]?.changes).toMatchObject([{ isBehind: true }]);
  });

  it("tells of a lone number though its digits stand elsewhere, but not when its card moved", async () => {
    const page = (...numbers: string[]) => [
      textAt("main0>p0", "Dec 12, 15 stores"),
      textAt("main0>section0>h20", "Open orders", 60),
      ...numbers.map((text, at) => textAt(`main0>section0>b${at}`, text, 90, at * 40))
    ];
    const { screens } = await walked(app({ "": page("12") }), app({ "": page("15", "3") }));
    expect(found(screens[0])).toEqual([": 12 → ", ":  → 15", ":  → 3"]);
    const behind = app({ Today: page().slice(0, 1), Orders: page("12") });
    expect(found((await walked(app({ "": page("12") }), behind)).screens[0])).toEqual([]);
  });

  it("does not call a screen the same where a word is said less often, and says so", async () => {
    const page = (...texts: string[]) =>
      app({ "": texts.map((text, at) => textAt(`main0>p${at}`, text, at * 30)) });
    const { screens, moved } = await walked(page("New", "Search", "New"), page("Search", "New"));
    expect(found(screens[0])).toEqual([]);
    expect([...moved]).toEqual([["New", "in fewer places now"]]);
    expect(sameScreens(screens.map(summaryOf)).map(([says]) => says)).toEqual([
      "Otherwise the same words and numbers"
    ]);
  });

  it("takes a link to a view of the first screen for no screen of its own", async () => {
    const views = { All: orders("300", "240"), China: orders("300") };
    const china = { views: { "": orders("300") } };
    const version = (links: Record<string, string>) => ({ "": { views, links }, china });
    const linked = version({ china: "300 to order in China" });
    for (const pair of [[linked, version({})] as const, [version({}), linked] as const]) {
      const { screens, alone } = await walked(...pair);
      expect([screens.length, alone]).toEqual([1, []]);
    }
  });

  it("says that a cell is empty now, whatever else has its number or a dash", async () => {
    const list = (...days: string[]) =>
      tableOf(days.map((Days, at) => ({ Item: `CS-${at}`, Days })));
    const [before, after] = [list("12", "", "–", "30"), list("", "–", "12", "30")];
    const { screens } = await walked(app({ "": before }), app({ "": after }));
    expect(found(screens[0])).toEqual([": – → 12", ": 12 → ", ":  → –"]);
  });

  it("looks once at a page that has two addresses, by the name the app has for it", async () => {
    const links = { today: "Today", notes: "Notes" };
    const plan = { views: { "": orders("300") }, links, stops: ["no item 7"] };
    const version = { "": plan, today: plan, notes: { views: { "": orders("12") } } };
    const { screens } = await walked(version, version);
    // What it stops at is not said of the next page.
    expect(screens.map(({ label, stops }) => [label, ...stops[1]])).toEqual([
      ["Today", "no item 7"],
      ["Notes"]
    ]);
  });

  it("says what is on every screen with the first of them", async () => {
    const version = (name: string, notes: string): MadeUpApp => {
      const page = (...quantities: string[]) => ({
        views: { "": [textAt("nav0>p0", name), ...orders(...quantities)] },
        links: { notes: "Notes", prices: "Prices" }
      });
      return { "": page("300"), notes: page(notes), prices: page(notes, "12") };
    };
    const { screens } = await walked(version("Summer menu", "7"), version("Winter menu", "8"));
    const [menu, stock] = [": Summer menu → Winter menu", ": 7 → 8"];
    expect(screens.map(found)).toEqual([[menu], [stock], [stock]]);
    expect(screens.map(({ around }) => around.length)).toEqual([0, 1, 1]);
  });

  it("tells of the same move at the same place again when its label or its card is another", async () => {
    const page = (label: string, titles: string[], count: string) => ({
      views: {
        "": [
          textAt("main0>div0>p0", label),
          textAt("main0>div0>b0", count, 20),
          ...cardsOf(titles.map((title) => [[title], ["in dollars", `$${count}`]]))
        ]
      },
      links: { orders: "Orders" }
    });
    const version = (count: string): MadeUpApp => ({
      "": page("Late deliveries", ["Sales", "Waste"], count),
      orders: page("Open orders", ["Rent", "Tips"], count)
    });
    const { screens } = await walked(version("3"), version("4"));
    const all = [": 3 → 4", ": $3 → $4", ": $3 → $4"];
    expect(screens.map(found)).toEqual([all, all]);
  });

  it("opens the screen anew where one view lies over the switch to the next", async () => {
    const views = { All: orders("300"), China: orders("1,512"), USA: orders("90") };
    const covers = ["China", "USA"] as const;
    const { screens, old } = await walked(app(views, { covers }), app(views));
    expect(screens[0]).toMatchObject({ seen: ["", "China", "USA"], unseen: 0 });
    expect(old).toEqual(["open ", "press China", "open ", "press USA"]);
  });

  it("looks at each group of switches with the ones before it as they were", async () => {
    const views = { All: orders("300"), China: orders("90") };
    const version = app(views, { sorting: ["By name", "By need"] });
    const { screens, now } = await walked(version, version);
    expect(screens[0]?.seen).toEqual(["", "China", "By need"]);
    expect(now).toEqual(["open ", "press China", "press All", "press By need"]);
    // What China shows by need was not looked at. With one group alone nothing is left out.
    const { screens: single } = await walked(app(views), app(views));
    expect([...screens, ...single].map(({ isMixed }) => isMixed)).toEqual([true, false]);
  });

  it("looks behind the switches that only one view has, after all that were there at first", async () => {
    const views = { Overview: orders("300"), Details: orders("17"), Notes: orders("5") };
    const version = (late: string) =>
      app(views, { inside: { Details: { Open: orders("9"), Late: orders(late) } } });
    const { screens } = await walked(version("41"), version("82"));
    expect(screens[0]?.seen).toEqual(["", "Details", "Notes", "Details, Open", "Details, Late"]);
    expect(found(screens[0])).toEqual(["Details, Late: 41 → 82"]);
  });

  it("does not call a screen the same that never came to rest, and presses nothing there", async () => {
    const views = { All: orders("300"), China: orders("90") };
    const { screens, now } = await walked(app(views), app(views, { restless: true }));
    expect(screens[0]).toMatchObject({ restless: [false, true], unseen: 1 });
    expect(screens.map(summaryOf).map(isSame)).toEqual([false]);
    expect(now).toEqual(["open "]);
  });

  it("tells what only a phone shows from what a desk showed before", async () => {
    const card = (quantity: string, days: string) =>
      app({ "": [textAt("main0>b0", quantity), textAt("main0>i1", `${days} days left`, 20)] });
    const { screens } = await walked(app({ "": orders("1,512") }), app({ "": orders("1,308") }), [
      card("1,512", "12"),
      card("1,308", "9")
    ]);
    expect(found(screens[0])).toEqual([
      ": 1,512 → 1,308",
      "On a phone: 12 days left → 9 days left"
    ]);
    // On its picture both are marked.
    expect(screens[0]?.views.map(({ marks }) => marks.length)).toEqual([1, 2]);
  });
});

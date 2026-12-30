import { ask, call } from "./data.js";
import { planFor } from "./rule.js";

const app = window.__OXY_APP__;
const root = document.getElementById("root");
const whole = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 });
const money = new Intl.NumberFormat("en-US", {
  style: "currency",
  currency: "USD",
  maximumFractionDigits: 0
});

function make(tag, props = {}, ...children) {
  const element = Object.assign(document.createElement(tag), props);
  element.append(...children);
  return element;
}

const today = () => new Date().toISOString().slice(0, 10);
const daysAgo = (days) => new Date(Date.now() - days * 86_400_000).toISOString().slice(0, 10);

async function itemsToPlan() {
  const [items, suppliers, sold, stock] = await Promise.all([
    ask({
      topic: "order_plan",
      dimensions: [
        "items.item_number",
        "items.item_name",
        "items.supplier_id",
        "items.is_discontinued"
      ],
      measures: ["items.unit_cost", "items.safety_stock", "items.pack_size"]
    }),
    ask({
      topic: "order_plan",
      dimensions: ["suppliers.supplier_id", "suppliers.supplier_name"],
      measures: ["suppliers.lead_time_days"]
    }),
    ask({
      topic: "sales",
      dimensions: ["item_sales.item_number"],
      measures: ["item_sales.units_sold"],
      filters: [
        { field: "item_sales.sale_date", op: "in_date_range", from: daysAgo(30), to: today() }
      ]
    }),
    ask({
      topic: "stock",
      dimensions: ["stock_on_hand.item_number"],
      measures: ["stock_on_hand.units_on_hand"]
    })
  ]);
  const by = (rows, key) => new Map(rows.map((row) => [row[key], row]));
  const [supplierOf, soldOf, stockOf] = [
    by(suppliers, "supplier_id"),
    by(sold, "item_number"),
    by(stock, "item_number")
  ];
  return items
    .filter((item) => !item.is_discontinued)
    .map((item) => ({
      number: item.item_number,
      name: item.item_name,
      supplier: supplierOf.get(item.supplier_id)?.supplier_name ?? "No supplier",
      leadTimeDays: Number(supplierOf.get(item.supplier_id)?.lead_time_days ?? 0),
      unitCost: Number(item.unit_cost),
      safetyStock: Number(item.safety_stock),
      packSize: Number(item.pack_size),
      unitsSold: Number(soldOf.get(item.item_number)?.units_sold ?? 0),
      onHand: Number(stockOf.get(item.item_number)?.units_on_hand ?? 0)
    }));
}

function rowOf(item) {
  const plan = planFor(item);
  const number = (text, wide) => make("td", { className: `number${wide ? " wide" : ""}` }, text);
  return make(
    "tr",
    {},
    make("td", {}, make("strong", {}, item.number), make("div", {}, item.name)),
    make("td", { className: "wide" }, item.supplier),
    number(whole.format(plan.quantity)),
    number(money.format(plan.cost)),
    number(whole.format(plan.perDay), true),
    number(whole.format(item.onHand), true)
  );
}

async function orderPlan() {
  const items = await itemsToPlan();
  const total = items.reduce((sum, item) => sum + planFor(item).cost, 0);
  const headings = ["Item", "Supplier", "Order qty", "Est. cost", "Sold / day", "On hand"];
  const wide = new Set(["Supplier", "Sold / day", "On hand"]);
  return [
    make("h1", {}, "Order plan"),
    make("p", { id: "count" }, `${items.length} items`),
    make("p", {}, "To order ", make("strong", { id: "total" }, money.format(total))),
    make(
      "table",
      {},
      make(
        "thead",
        {},
        make(
          "tr",
          {},
          ...headings.map((text) => make("th", { className: wide.has(text) ? "wide" : "" }, text))
        )
      ),
      make("tbody", {}, ...items.map(rowOf))
    )
  ];
}

async function notes() {
  const { notes: saved } = await call("list-notes");
  const field = make("input", { ariaLabel: "New note", placeholder: "Write a note" });
  const said = make("p", { className: "error" });
  const save = make("button", { type: "button" }, "Save");
  save.addEventListener("click", async () => {
    try {
      await call("save-note", { text: field.value });
      await show();
    } catch (error) {
      said.textContent = error.message;
    }
  });
  return [
    make("h1", {}, "Notes"),
    make("p", {}, field, " ", save),
    said,
    make("ul", {}, ...saved.map((note) => make("li", {}, note.text)))
  ];
}

async function show() {
  const screen = location.pathname.slice(app.basePath.length);
  const links = make(
    "nav",
    {},
    make("a", { href: app.basePath }, "Order plan"),
    make("a", { href: `${app.basePath}notes` }, "Notes")
  );
  try {
    root.replaceChildren(links, ...(await (screen === "notes" ? notes() : orderPlan())));
  } catch (error) {
    root.replaceChildren(links, make("p", { className: "error" }, error.message));
  }
}

await show();

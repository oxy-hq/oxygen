/** Which amounts add up to which: a bill's total, what discounts leave of the sales, `total_spend`. */

/** Words beside another amount's name that do not make it a part of that one. */
export const NO_PART =
  /total|gross|(^|_)net(_|$)|avg|average|unit_|all|prior|previous|last|_ly|forecast|missed|expected|planned|adjusted|original|plausible|max|cumul/;

/** An amount that is others added up, or what is left of one. */
export interface Sum {
  plus: string[];
  minus: string[];
}

const ADDED =
  /^((sales_)?tax(es)?|shipping|freight|delivery|tips?|gratuity|(service_)?fees?)(_(amount|cost|total|charge|fee))?$/;
const TAKEN_OFF = /^(total_)?(discounts?|refunds?|returns?|voids?|comps?)(_(amount|total))?$/;

const BILL = /^(grand_|invoice_|bill_|order_)?total(_amount|_due)?$/;
const SUMS: Array<{ name: RegExp; of: RegExp; plus?: RegExp; minus?: RegExp }> = [
  { name: BILL, of: /^(sub_?total|lines)(_amount|_total)?$/, plus: ADDED, minus: TAKEN_OFF },
  // What is called the amount has its discount taken off already.
  { name: BILL, of: /^amount$/, plus: ADDED },
  { name: /^net_(sales|revenue)$/, of: /^gross_(sales|revenue)$/, minus: TAKEN_OFF },
  { name: /^regular_hours$/, of: /^(labou?r_|total_)?hours$/, minus: /^overtime_hours$/ },
  { name: /^regular_labou?r_cost$/, of: /^labou?r_cost$/, minus: /^overtime_labou?r_cost$/ }
];

const TOTAL = /^((?:[a-z\d]+_)*?)total_([a-z_]+)$/;

/** What of one table a total adds up: `total_spend` beside `print_spend` and `radio_spend`. */
export function partsIn(name: string, table: ReadonlySet<string>): string[] {
  const [, kind = "", what] = name.match(TOTAL) ?? [];
  if (!what) return [];
  // `web_total_units` adds up what `total_units` does, some of it under a name of its own.
  const start = table.has(`total_${what}`) ? "" : kind;
  const others = [...table].flatMap((one) => {
    const [, more = start, its] = one.match(TOTAL) ?? [];
    return its === what && more !== start ? [more] : [];
  });
  return [...table]
    .filter(
      (one) =>
        one.startsWith(start) &&
        one.endsWith(`_${what}`) &&
        !NO_PART.test(one.slice(start.length, -what.length - 1)) &&
        !others.some((more) => one.startsWith(more))
    )
    .map((one) => (table.has(kind + one) ? kind + one : one));
}

/** What `name` adds up, where `all` amounts beside it, or those of one table, say so. */
export function sumOf(
  name: string,
  all: string[],
  tables: ReadonlyArray<ReadonlySet<string>>
): Sum | undefined {
  const ofRule = (rule: (typeof SUMS)[0]) => all.find((one) => rule.of.test(one));
  const rule = SUMS.find((one) => one.name.test(name) && ofRule(one));
  const of = rule && ofRule(rule);
  if (of) {
    const others = all.filter((one) => one !== name);
    const plus = [of, ...others.filter((one) => rule.plus?.test(one))];
    return { plus, minus: others.filter((one) => rule.minus?.test(one)).slice(0, 1) };
  }
  const found = tables.filter((table) => table.has(name)).map((table) => partsIn(name, table));
  const [plus = []] = found.sort((a, b) => b.length - a.length);
  return plus.length > 1 ? { plus: plus.sort(), minus: [] } : undefined;
}

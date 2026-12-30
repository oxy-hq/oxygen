/**
 * Codes for made-up things: item numbers, order numbers, ids. One of the kind
 * the data model shows, where it shows one.
 */

import { seedOf, stir } from "./chance.js";
import type { Columns } from "./columns.js";
import { sortOfCode, stemOf, type Things } from "./things.js";
import { isCode, lookOf } from "./words.js";

/** `guid`, `store_id` and `last_store_guid`: a thing has one id, whatever a column calls it. */
const IS_ID = /(^|_)(id|guid|uuid|key)$/;
const lastWordOf = (column: string): string => sortOfCode(column).split("_").at(-1) as string;

/** How the codes of each column look, over the whole model: a table that shows none borrows it. */
export class Looks {
  private readonly byColumn = new Map<string, string>();

  constructor(
    tables: Iterable<Columns>,
    private readonly things: Things
  ) {
    for (const column of [...tables].flatMap((columns) => [...columns.values()])) {
      const look = isCode(column) ? lookOf(column) : undefined;
      if (look && !this.byColumn.has(column.name)) this.byColumn.set(column.name, look);
    }
  }

  /** What the codes of `thing` look like in `column`, there or where another column names it the same way. */
  of(column: string, thing: string): string | undefined {
    const isId = IS_ID.test(column);
    const own = isId ? undefined : this.byColumn.get(column);
    // `cost_item` holds an `item_number`, and `clicked_upc` a `upc`.
    const last = lastWordOf(column);
    const isAlike = (other: string): boolean =>
      isId ? IS_ID.test(other) : other === `${last}_number` || lastWordOf(other) === last;
    const alike = [...this.byColumn].find(
      ([other]) => isAlike(other) && this.things.named(other) === thing
    );
    return own ?? alike?.[1];
  }
}

const LETTERS = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

/** `B0` and eight letters or digits, as a marketplace gives them out: one for each `thing`. */
function asin(number: number, thing: string): string {
  const seed = stir(seedOf(`asin of ${thing}`), number);
  const letters = Array.from({ length: 8 }, (_, at) => LETTERS[stir(seed, at) % LETTERS.length]);
  return `B0${letters.join("")}`;
}

/** `CS-1007` for number 7, when `CS-1001` is the code the model shows. */
function like(look: string, number: number): string | undefined {
  const [, before, digits, after] = look.match(/^(.*?)(\d+)(\D*)$/) ?? [];
  if (before === undefined || digits === undefined) return undefined;
  const from = Number(digits.slice(-9));
  // Neighbours in a long number are rarely in use together.
  const step = digits.length > 4 ? 37 : 1;
  return `${before}${String(from + (number - 1) * step).padStart(digits.length, "0")}${after}`;
}

/** What codes look like by the name of their column alone. */
const BY_NAME: Array<[column: RegExp, code: (number: number, thing: string) => string]> = [
  [/asin/, asin],
  [/sku/, (number) => `SKU-${1000 + number}`],
  [
    /(^|_)(s?upc|ean|gtin|isbn|barcode)/,
    (number) => String(700_000_000_000 + ((number * 7_919_003_017) % 90_000_000_000))
  ],
  [/invoice|bill/, (number) => `INV-${20_000 + number}`],
  [/(^|_)po(_|$)|purchase/, (number) => `PO-${20_000 + number}`],
  [/(^|_)zip/, (number) => String(90_000 + number)],
  [/item|part|product/, (number) => `IT-${1000 + number}`]
];

/** Counted from 1 within something larger, such as the lines of an order. */
const COUNTED = /revision|version|attempt|position|seq|rank|(^|_)(line|row|step|sort)(_|$)/;

/** The code of thing `number` in `column`; a number when the column holds numbers. */
export function codeOf(
  column: { name: string; kind: string },
  thing: string,
  number: number,
  look: string | undefined
): string | number {
  const said = column.name.toLowerCase();
  const name = IS_ID.test(said) ? `${thing}_id` : said;
  const shown = look && like(look, number);
  if (column.kind === "number") {
    if (COUNTED.test(name)) return number;
    return shown && /^\d+$/.test(shown) ? Number(shown) : 1000 + number;
  }
  if (shown) return shown;
  const usual = BY_NAME.find(([says]) => says.test(name));
  if (usual) return usual[1](number, thing);
  if (/(id|key|no|number)$/.test(name)) return String(10_000 + thing.length * 90 + number * 37);
  return `${stemOf(name).slice(0, 3).toUpperCase()}-${100 + number}`;
}

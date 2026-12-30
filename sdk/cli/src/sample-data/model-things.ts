/** The things each view of a data model names, by one name for one thing. */

import type { Column, ViewColumns } from "./columns.js";
import type { DataModel, Dimension, Entity } from "./data-model.js";
import { plainly } from "./owners.js";
import { isAnother } from "./products.js";
import {
  GENERIC,
  kindOf,
  type Named,
  namedAlone,
  plainName,
  SEARCH_TERM,
  stemOf,
  Things
} from "./things.js";
import { Unions } from "./unions.js";
import type { ViewSql } from "./view-sql.js";
import { isReportDate } from "./words.js";

/** The entities of a view, by the columns their keys read. */
const namedIn = (entities: Entity[], { behind }: ViewColumns): Named[] =>
  entities.map(({ name, primary, keys }) => ({
    thing: name,
    primary,
    columns: [...new Set(keys.flatMap((key) => behind.get(key) ?? [key]))]
  }));

const singleKey = ({ columns }: Named): string | undefined =>
  columns.length === 1 && !GENERIC.test(columns[0] as string) ? columns[0] : undefined;

/** One name for the things whose keys are held by one column, or that share a name. */
function agreeOnNames(all: Map<string, Named[]>): void {
  const groups = new Unions();
  const every = [...all.values()].flat();
  for (const named of every) {
    const key = singleKey(named);
    if (key) groups.join(`thing ${named.thing}`, `column ${key}`);
    if (key && namedAlone(key) === SEARCH_TERM) {
      groups.join(`thing ${named.thing}`, `thing ${SEARCH_TERM}`);
    }
  }
  const shortest = new Map<string, string>();
  for (const { thing } of every) {
    const group = groups.of(`thing ${thing}`);
    // The row of a campaign is that campaign.
    const name = thing.replace(/_row$/, "");
    const known = shortest.get(group);
    if (!known || name.length < known.length) shortest.set(group, name);
  }
  shortest.set(groups.of(`thing ${SEARCH_TERM}`), SEARCH_TERM);
  for (const named of every) {
    named.thing = shortest.get(groups.of(`thing ${named.thing}`)) ?? named.thing;
  }
}

const wordsOf = (name: string): string[] => name.split("_").filter((word) => word.length > 2);

/** Does this text column of a thing's own table name the thing, as `item_number` names an item? */
function namesItsOwn(column: Column, own: Named): boolean {
  const key = own.columns[0] as string;
  if (column.kind !== "text" || column.name === key || isAnother(column.name)) return false;
  if (!/(number|sku|asin|code|name|title)$/.test(column.name)) return false;
  if (/(name|title)$/.test(column.name) && GENERIC.test(plainName(column.name))) return true;
  // `po_number` beside a `purchase_order_id`.
  if (stemOf(column.name) === plainly(stemOf(key))) return true;
  const words = new Set([...wordsOf(stemOf(key)), ...wordsOf(own.thing)]);
  // `store_name` of a payment is described as the store of the payment, and names no payment.
  const sort = kindOf(stemOf(column.name)).kind;
  const alike = sort === "other" || sort === kindOf(own.thing).kind;
  const said = alike ? column.says.toLowerCase().split(/\W+/).slice(0, 8) : [];
  return [...stemOf(column.name).split("_"), ...said].some((word) => words.has(word));
}

export interface ModelThings {
  things: Things;
  /** The things each view names, by the view's name. */
  named: Map<string, Named[]>;
}

/** `supplier|item` in a description, or the same said in words. */
const WITH_BARS = /\w+(?:\|\w+)+/;
const TOGETHER = /\bsynthetic\b|\b(joined|composite|combined|concatenated) (key|of|from)\b/i;

/**
 * Whether the key of a view is put together from several columns: the key of a
 * campaign and a month is the name of neither. The view's own SQL says so, or
 * that of the view it is a copy of, or the description.
 */
function isTogether(view: string, key: Column | undefined, sqls: Map<string, ViewSql>): boolean {
  if (!key) return false;
  const written = [view, view.replace(/_metrics$/, "")].flatMap(
    (name) => sqls.get(name)?.joined.get(key.name) ?? []
  );
  const parts = written.length ? written : (key.says.match(WITH_BARS)?.[0].split("|") ?? []);
  const telling = new Set(parts.filter((part) => !isReportDate(part)));
  return telling.size > 1 || (!parts.length && TOGETHER.test(key.says));
}

/** Takes in what the views call the columns of their sources: what most of them say goes. */
function learnCalls(sqls: Map<string, ViewSql>, things: Things): void {
  const times = new Map<string, Map<string, number>>();
  for (const [column, called] of [...sqls.values()].flatMap(({ calls }) => calls)) {
    if (GENERIC.test(called) || !things.named(called)) continue;
    const seen = times.get(column) ?? new Map<string, number>();
    times.set(column, seen.set(called, (seen.get(called) ?? 0) + 1));
  }
  for (const [column, seen] of times) {
    const [most] = [...seen].sort(([a, x], [b, y]) => y - x || (a < b ? -1 : 1));
    if (most) things.sameAs(column, most[0]);
  }
}

/** Takes in the other names: `sku_online` and the key of a listing, both called `web code`, are one. */
function learnSynonyms({ views }: DataModel, named: Map<string, Named[]>, things: Things): void {
  const keys = new Map<string, Set<string>>();
  // One word alone may be the name of much.
  const others = ({ synonyms }: Dimension): string[] =>
    synonyms.filter((one) => one.includes(" ")).map((one) => one.toLowerCase());
  for (const { name, dimensions } of views.values()) {
    const own = named.get(name)?.find(({ primary }) => primary);
    const key = own && dimensions.find((one) => one.name === singleKey(own));
    for (const called of key ? others(key) : []) {
      keys.set(called, (keys.get(called) ?? new Set()).add((key as Dimension).name));
    }
  }
  for (const dimension of [...views.values()].flatMap(({ dimensions }) => dimensions)) {
    const [key, ...more] = new Set(others(dimension).flatMap((one) => [...(keys.get(one) ?? [])]));
    if (key && !more.length) things.sameAs(dimension.name, key);
  }
}

/** The things of a data model, and which of them each view names. */
export function thingsOf(
  model: DataModel,
  columns: Map<string, ViewColumns>,
  sqls: Map<string, ViewSql>
): ModelThings {
  const named = new Map<string, Named[]>();
  for (const view of model.views.values()) {
    named.set(view.name, namedIn(view.entities, columns.get(view.name) as ViewColumns));
  }
  agreeOnNames(named);
  const things = new Things(named.values());
  const keys = new Set(things.columnsNaming());
  for (const [view, all] of named) {
    const own = all.find(({ primary }) => primary);
    if (own?.columns.length !== 1) continue;
    const key = columns.get(view)?.columns.get(own.columns[0] as string);
    if (isTogether(view, key, sqls)) continue;
    for (const column of columns.get(view)?.columns.values() ?? []) {
      if (!keys.has(column.name) && namesItsOwn(column, own)) things.names(column.name, own.thing);
    }
  }
  learnSynonyms(model, named, things);
  learnCalls(sqls, things);
  for (const { columns: its } of columns.values()) {
    for (const column of its.keys()) things.speaks(column);
  }
  return { things, named };
}

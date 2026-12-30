/**
 * What a column is made of: its own words, those of every column it names, and
 * whatever decides the rows of the queries on the way, down to the tables that
 * nobody here fills.
 */

import { Made, pieceAt } from "./made.js";
import { BY_ROWS, type Clause, hasOneRow, type Query, type Select } from "./query.js";
import { referencesIn } from "./references.js";
import {
  allNames,
  type Order,
  type Passed,
  PLAIN,
  type Place,
  Sources,
  type Table
} from "./sources.js";
import { isSign, isWord, type SqlToken, split } from "./tokens.js";

/** What queries fill. Its rows are one thing, and every column rests on it. */
abstract class Filled implements Table {
  private readonly columns = new Map<string | number, Made>();
  private readonly decided = new Made(() => this.deciding());

  /** What decides its rows. */
  protected abstract deciding(): Made[];
  /** What a column says, whatever the rows. */
  protected abstract saidOf(name: string): Made[];
  abstract columnAt(at: number): Made[] | undefined;
  abstract all(): Made[];

  rows = (): Made[] => [this.decided];

  column = (name: string): Made[] => this.given(name, () => this.saidOf(name));

  protected given(column: string | number, said: () => Made[]): Made[] {
    const known = this.columns.get(column) ?? new Made(() => [...said(), this.decided]);
    this.columns.set(column, known);
    return [known];
  }
}

interface Own {
  name?: string;
  said: Made;
  /** For a star, what it passes on. */
  passed?: Passed;
}

/** The names of some columns by their place, when those of every star can be counted. */
function orderOf(list: readonly Own[]): Order | undefined {
  const orders = list.map(({ name, passed }) => (passed ? passed.order : [name]));
  return orders.includes(undefined) ? undefined : orders.flatMap((each) => each ?? []);
}

/** What is known of the columns in a list, as far as those of every star are. */
const knownOf = (list: readonly Own[]): Pick<Table, "names" | "order" | "isPart"> => ({
  names: allNames(list.map(({ name, passed }) => (name === undefined ? passed?.names : [name]))),
  order: orderOf(list),
  isPart: list.some(({ passed }) => passed?.isPart)
});

/** One SELECT, with what the names in it stand for. */
export class Selected extends Filled {
  readonly names?: ReadonlySet<string>;
  readonly order?: Order;
  readonly isOneRow: boolean;
  readonly isPart: boolean;
  readonly sources: Sources;
  /** Its columns in their order; one with a `REPLACE` stands behind its star. */
  readonly list: readonly Own[];
  private readonly clauses: Made[];

  constructor(
    select: Omit<Select, "named">,
    private readonly place: Place,
    readonly outer?: Selected
  ) {
    super();
    const { sources, columns, rows } = select;
    this.isOneRow = hasOneRow(select);
    this.sources = new Sources(
      sources,
      place,
      ({ query, table, alias }) => {
        if (query) return this.queryIn(query, alias);
        return table === undefined ? PLAIN : place.tableOf(table);
      },
      (tokens) => this.namesIn(tokens, 0),
      (tokens) => missingIn(tokens, this, [])
    );
    this.list = columns.map(({ name, tokens, star }, at) => {
      const passed = star && this.sources.passedBy(star);
      const words = (): string => this.sources.wordsOf(tokens);
      const said = this.saying(name ?? "SELECT", tokens, words, () => passed?.all() ?? [], at);
      return { name, said, passed };
    });
    this.clauses = rows.map((clause) => {
      const { word, tokens } = clause;
      const words = (): string => `${word} ${this.sources.wordsOf(tokens)}`;
      return this.saying(word.toUpperCase(), tokens, words, () => meantBy(clause, this.list));
    });
    const { names, order, isPart = false } = knownOf(this.list);
    this.names = names;
    this.order = order;
    this.isPart = isPart;
  }

  /** A query inside this one, which sees what stands around it. */
  private queryIn = (query: Query, name: string): Table =>
    tableOf(query, { ...this.place, slot: `${this.place.slot} ${name}` }, this);

  private saying(
    about: string,
    tokens: SqlToken[],
    words: () => string,
    more: () => Made[],
    before?: number
  ): Made {
    return new Made(
      () => [...this.namesIn(tokens, before), ...more()],
      () => ({
        ...pieceAt(this.place, about, tokens, words()),
        missing: () => missingIn(tokens, this, this.list.slice(0, before))
      })
    );
  }

  protected saidOf(name: string): Made[] {
    const own = this.list.find((each) => each.name === name);
    if (own) return [own.said];
    // The database makes up a name for one that has none: it can be any.
    const unnamed = this.list.filter((each) => each.name === undefined);
    return unnamed.flatMap(({ said, passed }) => passed?.column(name) ?? said);
  }

  protected deciding = (): Made[] => [...this.sources.rows(), ...this.clauses];

  /** The column at a place of the list; `undefined` when nobody can count those of a star in front of it. */
  columnAt(at: number): Made[] | undefined {
    const own = this.list[at];
    const isCounted = own && this.list.slice(0, at + 1).every(({ passed }) => !passed);
    if (isCounted) return this.given(at, () => [own.said]);
    const name = this.order?.[at];
    return name === undefined ? undefined : this.column(name);
  }

  all = (): Made[] => [...this.list.map(({ said }) => said), ...this.rows()];

  /** What the names in some words are made of; they can mean the columns of its list `before` them. */
  private namesIn(tokens: readonly SqlToken[], before?: number): Made[] {
    return [...referencesIn(tokens)].flatMap(({ field, query, of, name }) => {
      if (field) return this.place.pointedAt(field);
      if (query) return this.queryIn(query, "(…)").all();
      return (of && this.through(of, name)) || this.named(of ?? name, before);
    });
  }

  /** `source.name`, here or in the query around. */
  private through(source: string, name: string): Made[] | undefined {
    return this.sources.columnOf(source, name) ?? this.outer?.through(source, name);
  }

  /** What a bare name is made of. */
  private named(name: string, before?: number): Made[] {
    const own = this.list.slice(0, before).flatMap((each) => (each.name === name ? each.said : []));
    // A source can stand for a whole row of it.
    const made = this.sources.column(name) ?? this.sources.columnOf(name, "*");
    const around = own.length === 0 ? this.outer?.named(name) : undefined;
    return [...(made ?? around ?? []), ...own];
  }
}

/** The names in some words that nothing around them has, as far as all of its columns are known. */
function missingIn(tokens: readonly SqlToken[], at: Selected, own: readonly Own[]): string[] {
  // `x -> x + 1` has names of its own.
  if (tokens.some((token) => isSign(token, "->"))) return [];
  const isNowhere = (around: Selected | undefined, name: string, of?: string): boolean =>
    !around || (around.sources.lacks(name, of) && isNowhere(around.outer, name, of));
  return [...referencesIn(tokens)].flatMap(({ name, of }) => {
    const isOwn = of === undefined && own.some((each) => each.name === name);
    return !/^\*?$/.test(name) && !isOwn && isNowhere(at, name, of) ? [name] : [];
  });
}

/** The columns that a clause means and does not name: `GROUP BY 1`, or all of them, as `DISTINCT`. */
function meantBy({ word, tokens }: Clause, list: readonly Own[]): Made[] {
  const all = list.map(({ said }) => said);
  if (word === "distinct" || BY_ROWS.test(word)) return tokens.length === 0 ? all : [];
  if (!word.endsWith(" by")) return [];
  if (isWord(tokens[0], "all")) return all;
  return split(tokens, ",").flatMap(([first]) => {
    if (first?.kind !== "number") return [];
    const at = Number(first.text);
    // Nobody can count what a star passes on.
    return list.some(({ passed }) => passed) ? all : all.slice(at - 1, at);
  });
}

/** Several queries that fill one table, which can have other columns as well. */
export class Together extends Filled {
  constructor(protected readonly tables: readonly Table[]) {
    super();
  }

  protected saidOf(name: string): Made[] {
    return this.tables.flatMap((each) => each.column(name));
  }

  protected deciding = (): Made[] => this.tables.flatMap((each) => each.rows());

  all = (): Made[] => this.tables.flatMap((each) => each.all());

  /** Nobody knows in which order each of them has its columns. */
  columnAt(_at: number): Made[] | undefined {
    return undefined;
  }
}

/** A `UNION` takes its columns by their order, and names them after its first SELECT. */
class Union extends Together {
  readonly names?: ReadonlySet<string>;
  readonly order?: Order;
  readonly isPart?: boolean;

  constructor(private readonly selects: readonly Selected[]) {
    super(selects);
    this.names = selects[0]?.names;
    this.order = selects[0]?.order;
    this.isPart = selects[0]?.isPart;
  }

  protected override saidOf(name: string): Made[] {
    const [first] = this.selects;
    const at =
      first?.order?.indexOf(name) ?? first?.list.findIndex((own) => own.name === name) ?? -1;
    return this.selects.flatMap((each) => {
      const isThere = each.names?.has(name) ?? each.list.some(({ passed }) => passed);
      return each.columnAt(at) ?? (isThere ? each.column(name) : each.all());
    });
  }

  override columnAt(at: number): Made[] | undefined {
    const all = this.selects.map((each) => each.columnAt(at));
    if (all.includes(undefined)) return undefined;
    return this.given(at, () => all.flatMap((each) => each ?? []));
  }
}

/** A statement that changes rows once they are in a table: all of its columns rest on it. */
export const changing = (statement: SqlToken[], names: string[], place: Place): Table => {
  const words = statement.map(({ text }) => text).join(" ");
  const change = new Made(
    () => names.flatMap((name) => place.tableOf(name).all()),
    () => pieceAt(place, statement[0]?.text.toUpperCase() ?? "", statement, words)
  );
  return { ...PLAIN, rows: () => [change], all: () => [change] };
};

const TABLES = new WeakMap<Query, Table>();

/** What a query gives, seen from the place where it stands. */
export function tableOf(query: Query, place: Place, outer?: Selected): Table {
  const known = TABLES.get(query);
  if (known) return known;
  const selects = query.map((select, index) => {
    let at = { ...place, slot: query.length === 1 ? place.slot : `${place.slot}[${index}]` };
    for (const [name, inside] of select.named) {
      const before = at;
      const own = { ...before, slot: `${place.slot} ${name}` };
      // Each sees those in front of it, and a name stands for the last one that has it.
      at = {
        ...before,
        tableOf: (asked) => (asked === name ? tableOf(inside, own, outer) : before.tableOf(asked))
      };
    }
    return new Selected(select, at, outer);
  });
  const [first] = selects;
  const isByName = query.some(({ rows }) => rows.some(({ word }) => word.endsWith("by name")));
  const several = isByName ? new Together(selects) : new Union(selects);
  const table = first && selects.length === 1 ? first : several;
  TABLES.set(query, table);
  return table;
}

/** The FROM of one SELECT: what its sources hold, how they are joined, and which of them a name means. */

import { followed, Made, type Piece, pieceAt, type SqlText } from "./made.js";
import { type Column, type Source, startsQuery } from "./query.js";
import { isReference } from "./references.js";
import { isSign, isWord, reaches, type SqlToken } from "./tokens.js";

export type Order = readonly (string | undefined)[];

/** Something that stands in a FROM. */
export interface Table {
  /** The names of its columns; `undefined` when only the database knows them. */
  readonly names?: ReadonlySet<string>;
  /** The same by their place, when they can be counted; one without a name is `undefined`. */
  readonly order?: Order;
  /** Whether it has one row, whatever it is made of. */
  readonly isOneRow?: boolean;
  /** Whether it can have more columns than these: rows are only added to it here. */
  readonly isPart?: boolean;
  column(name: string): Made[];
  /** The column at a place of its list; `undefined` when nobody can count them. */
  columnAt(at: number): Made[] | undefined;
  /** What decides its rows. */
  rows(): Made[];
  /** Every column of it, and what decides its rows. */
  all(): Made[];
}

/** The names of several tables together; `undefined` when those of one are not known. */
export const allNames = (
  lists: readonly (Iterable<string> | undefined)[]
): Set<string> | undefined =>
  lists.includes(undefined) ? undefined : new Set(lists.flatMap((each) => [...(each ?? [])]));

/** One that is filled elsewhere. */
export const PLAIN: Table = {
  column: () => [],
  columnAt: () => undefined,
  rows: () => [],
  all: () => []
};

/** Where a query stands. */
export interface Place {
  slot: string;
  text: SqlText;
  /** What a name in FROM stands for. */
  tableOf(name: string): Table;
  /** What a `{{view.field}}` points at. */
  pointedAt(token: SqlToken): Made[];
}

/** Where nobody can count the columns of a table, all that is known of one is its place in a list. */
const placed = (table: Table, name: string, at: number, place: Place): Made =>
  new Made(table.all, () => pieceAt(place, name, [], `column ${at + 1}`));

/** Its columns have other names here, by their place; those behind the list keep theirs. */
const renamed = (table: Table, names: string[], place: Place): Table => ({
  names: table.names && new Set([...names, ...[...table.names].slice(names.length)]),
  order: table.order && [...names, ...table.order.slice(names.length)],
  isPart: table.isPart,
  column: (name) => {
    const at = names.indexOf(name);
    if (at < 0) return table.column(name);
    return table.columnAt(at) ?? [placed(table, name, at, place)];
  },
  columnAt: (at) => table.columnAt(at),
  rows: () => table.rows(),
  all: () => table.all()
});

/** One that a query only adds rows to: it was there before, and can have other columns as well. */
export const addedTo = (table: Table): Table => ({
  names: table.names,
  order: table.order,
  isPart: true,
  column: (name) => table.column(name),
  columnAt: (at) => table.columnAt(at),
  rows: () => table.rows(),
  all: () => table.all()
});

/** `PIVOT (…)` makes columns of its own from all that the table has. */
const pivoted = (table: Table): Table => ({
  column: () => table.all(),
  columnAt: () => undefined,
  rows: () => table.rows(),
  all: () => table.all()
});

/** What a star stands for. */
export type Passed = Pick<Table, "names" | "order" | "isPart" | "column" | "all">;

interface Joined {
  source: Source;
  table: Table;
  /**
   * What stands for it in the words of a piece. A query is followed, and so is a
   * table that is filled here: its name says nothing, but which one it is of
   * several that stand there, and the database it is in.
   */
  said: string;
  /** How it is joined, and the rows it has: what is taken from it rests on this. */
  join: Made;
  /** What it does to the rows of the SELECT when nothing is taken from it. */
  rows: Made;
}

/** One that leaves every row of those before it where it is. */
const isLeft = ({ join }: Source): boolean =>
  join.includes("left") && !/\b(?:semi|anti)\b/.test(join);

export class Sources {
  private readonly joined: readonly Joined[];

  constructor(
    sources: readonly Source[],
    private readonly place: Place,
    tableOf: (source: Source) => Table,
    /** What the names in some words of the SELECT are made of. */
    namesIn: (tokens: readonly SqlToken[]) => Made[],
    /** Those of them that none of its sources has. */
    private readonly missingIn: (tokens: readonly SqlToken[]) => string[]
  ) {
    this.joined = sources.map((source, at) => {
      const plain = tableOf(source);
      const isPivot = isWord(source.more[0], "pivot", "unpivot");
      const own = isPivot ? pivoted(plain) : plain;
      const table = source.names ? renamed(own, source.names, place) : own;
      const isAgain = ({ table }: Source): boolean => Boolean(table) && table === source.table;
      const again = " again".repeat(sources.slice(1, at).filter(isAgain).length);
      const { table: name = source.alias } = source;
      const said = `${plain === PLAIN ? name : name.split(".").slice(0, -2).join(".")}${again}`;
      const piece = (): Piece => this.pieceOf(source, said);
      // By every name that both sides have.
      const isNatural = source.join.includes("natural");
      const keys = () => (isNatural ? this.joined.flatMap((each) => each.table.all()) : []);
      const join = new Made(() => [...namesIn(source.more), ...keys(), ...table.rows()], piece);
      // One row beside each of the others leaves them as they are.
      const isBeside = table.isOneRow && /^(?:cross join)?$/.test(source.join);
      if (isBeside) return { source, table, said, join, rows: new Made(() => []) };
      if (!isLeft(source)) return { source, table, said, join, rows: join };
      const rows = new Made(
        () => [],
        () => ({ ...piece(), unused: join })
      );
      return { source, table, said, join, rows };
    });
  }

  private pieceOf({ join, alias, tokens, more }: Source, said: string): Piece {
    const words = `${said} ${this.wordsOf(more)}`.trim();
    const piece =
      join === ""
        ? pieceAt(this.place, "FROM", tokens, words && `from ${words}`)
        : pieceAt(this.place, join.toUpperCase(), tokens, `${join} ${words}`, alias);
    return { ...piece, missing: () => this.missingIn(more) };
  }

  rows(): Made[] {
    return this.joined.map(({ rows }) => rows);
  }

  /** The columns that a star passes on: those of one source or of all, but for some. */
  passedBy({ of, without, isAnew }: NonNullable<Column["star"]>): Passed {
    const among = of ? this.joined.filter(({ source }) => source.alias === of) : this.joined;
    const names = among.length > 0 ? allNames(among.map(({ table }) => table.names)) : undefined;
    for (const name of without) names?.delete(name);
    // Two sources can have a name in common, and only the database counts them then.
    const [only, ...more] = among;
    const order = more.length > 0 || isAnew ? undefined : only?.table.order;
    return {
      names,
      order: order?.filter((name) => name === undefined || !without.has(name)),
      isPart: among.some(({ table }) => table.isPart),
      column: (name) => (without.has(name) ? [] : (this.column(name, among) ?? [])),
      all: () => among.flatMap(({ table, join }) => [join, ...table.all()])
    };
  }

  /** The column of the source that has it, or of all of which nobody knows; `undefined` when there is none. */
  column(name: string, among = this.joined): Made[] | undefined {
    const sure = among.find(({ table }) => table.names?.has(name));
    const maybe = sure ? [sure] : among.filter(({ table }) => !table.names);
    return maybe.length > 0 ? maybe.flatMap((each) => taken(each, name)) : undefined;
  }

  /** `source.name`; `undefined` when no source is called that. */
  columnOf(source: string, name: string): Made[] | undefined {
    const joined = called(this.joined, source);
    return joined && taken(joined, name);
  }

  /** Whether every column here is known, or every one of `source`, and none is called `name`. */
  lacks(name: string, source?: string): boolean {
    const own = source === undefined ? this.joined : [called(this.joined, source)];
    return own.length > 0 && own.every((each) => each !== undefined && isWithout(each.table, name));
  }

  readonly wordsOf = (tokens: readonly SqlToken[]): string => wordsOf(tokens, this.joined);
}

/** Whether all columns of a table are known, and none is called that. */
export const isWithout = ({ names, isPart }: Table, name: string): boolean =>
  names?.has(name) === false && !isPart;

const called = (joined: readonly Joined[], name: string): Joined | undefined =>
  joined.find(({ source }) => source.alias === name) ??
  joined.find(({ source }) => source.table?.split(".").at(-1) === name);

/** What some words of a SELECT say, whatever its sources are called. */
function wordsOf(tokens: readonly SqlToken[], joined: readonly Joined[]): string {
  const words: string[] = [];
  for (let at = 0; at < tokens.length; at++) {
    if (isSign(tokens[at], "(") && startsQuery(tokens, at + 1)) {
      words.push("(query)");
      at = reaches(tokens, at);
    } else if (isReference(tokens, at)) {
      const { said, end } = columnAt(tokens, at, joined);
      words.push(said);
      at = end;
    } else {
      words.push(tokens[at]?.text ?? "");
    }
  }
  return words.join(" ");
}

/** What the name of a column says, and the last of its words. */
function columnAt(tokens: readonly SqlToken[], at: number, joined: readonly Joined[]) {
  const { text = "" } = tokens[at] ?? {};
  const isPart = isSign(tokens[at + 1], ".");
  const source = isPart ? called(joined, text) : undefined;
  const name = source ? (tokens[at + 2]?.text ?? "") : text;
  // Its columns only need the name of the first source once there is another one.
  const said = source && source !== joined[0] ? `${source.said} . ${name}` : name;
  const isFollowed = (isPart ? [source] : joined).some((each) => each?.table.names?.has(name));
  return { said: isFollowed ? followed(said) : said, end: source ? at + 2 : at };
}

/** What is taken from a source, and how that is joined: one query can stand there for this week and the last. */
const taken = ({ table, join }: Joined, name: string): Made[] => [
  ...(name === "*" ? table.all() : table.column(name)),
  join
];

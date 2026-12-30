/** Which numbers that apps read are made another way than in the live data model, and of what. */

import { fieldsNamedIn, type Question } from "../asks/question.js";
import type { AppReading, Spot } from "../asks/read-app.js";
import { around } from "../model/around.js";
import { type DataModel, modelNear } from "../model/data-model.js";
import type { Definitions } from "../model/definitions.js";
import type { Engine } from "../model/engine.js";
import type { SourceFiles } from "../run/resolve.js";
import {
  type Difference,
  differencesOf,
  handedOn,
  inShort,
  partingOf,
  piecesOf,
  type Said,
  unusedJoins
} from "../sql/differences.js";
import { leaveOut, type Made, type Piece } from "../sql/made.js";
import { nameOf, type Where } from "./failures.js";
import { sameModel, type Version } from "./version.js";

/** Fields that changed for the same reason. */
export interface Changed {
  /** `orders.units`, those that the most places read first. */
  fields: string[];
  /** What is not the same in what they are made of, the most telling first. */
  why: Said[];
  /** The places that read one of them. */
  at: (Where & { fields: string[] })[];
  /** SQL files that must run again before it shows. */
  runAgain: string[];
}

/** A join that numbers are as before with only if it finds one row at most. */
export interface JoinOnTrust {
  name: string;
  path: string;
  line: number;
  /** It is in the live version only, and `line` is of that one. */
  isGone: boolean;
}

export interface Changes {
  changed: Changed[];
  /** Joins that came or went, and that the numbers told to be as before take nothing from. */
  onTrust: JoinOnTrust[];
}

/** One version of a data model. */
interface Side {
  files: SourceFiles;
  model: DataModel;
  definitions: Definitions;
  engine: Engine;
}

interface Compared {
  differences: Difference[];
  joins: JoinOnTrust[];
}

const joinAt = ({ slot, text, tokens }: Piece, isGone: boolean): JoinOnTrust => ({
  name: slot.split(" ").at(-1) ?? "",
  path: text.path,
  line: text.lineAt(tokens[0]?.start ?? 0),
  isGone
});

/** Holds the fields of one version against those of the other, each once. */
class Comparison {
  private readonly known = new Map<string, Compared>();

  constructor(
    private readonly now: Side,
    private readonly live: Side
  ) {}

  /** By the names of its fields, what is not as before in a question. */
  in(question: Question): Map<string, Compared> {
    const beside = this.besideTheOthers(question);
    const outside = this.around(question, beside);
    // One that sums nothing up lists rows: which ones shows in all of its fields.
    const moved = question.measures.length > 0 ? question.measures : question.dimensions;
    const told = new Set(moved.flatMap((name) => this.of(name, beside).differences).map(keyOf));
    const fields = new Map<string, Compared>();
    for (const { name } of fieldsNamedIn(question)) {
      // What only one of the two has cannot be held against anything.
      if (!this.isInBoth(name)) continue;
      const { differences, joins } = this.of(name, beside);
      // Other rows are the news of the numbers, not of what these are split by.
      const own = moved.includes(name)
        ? [...differences, ...outside]
        : differences.filter((each) => !told.has(keyOf(each)));
      if (own.length > 0 || differences.length === 0) fields.set(name, { differences: own, joins });
    }
    return fields;
  }

  /** What is not as before in what the platform puts around the fields of a question. */
  private around(question: Question, beside: readonly string[]): Difference[] {
    const now = around(question, this.now, "others");
    const live = around(question, this.live, "the live ones");
    // One of the two does not have its topic, or a view of it.
    if (!now || !live) return [];
    const isKnown = now.frame !== undefined && live.frame !== undefined;
    const isJoinedAlike = !isKnown || now.frame === live.frame;
    const hidden = new Set([...now.fields, ...live.fields]);
    return [
      ...differencesOf(now.pieces, live.pieces),
      ...(isJoinedAlike ? [] : differencesOf(now.joins, live.joins)),
      ...[...hidden].filter(this.isInBoth).flatMap((name) => this.of(name, beside).differences)
    ];
  }

  /**
   * The queries that came to a `UNION` with a name of their own, for a question
   * that is split by that name: `SELECT 'returns' AS source, …`. Their rows
   * stand beside the others and move none of them.
   */
  private besideTheOthers({ dimensions }: Question): string[] {
    return dimensions.filter(this.isInBoth).flatMap((name) => {
      const [now = [], live = []] = this.named(name).map(handedOn);
      return differencesOf(now, live).flatMap(({ now: came, was }) => {
        const [, query, union = ""] = /^((.*\[)\d+\]) [^ ]*$/.exec(came?.slot ?? "") ?? [];
        const isName = came?.tokens.length === 1 && came.tokens[0]?.kind === "text";
        if (was || !query || !isName) return [];
        // What says something around them can hold the rows of all against each other; so can a LIMIT.
        const isHeld = ({ slot, about }: Piece): boolean =>
          !slot.startsWith(union) || /^(?:LIMIT|OFFSET)$/.test(about);
        return now.some(isHeld) ? [] : [query];
      });
    });
  }

  /** The SQL files that must run before a change in some files shows; none for one in the data model. */
  toRun(fields: readonly string[], changed: readonly string[]): string[] {
    const { sqlFiles, toRunFor } = this.now.definitions;
    return changed.some((path) => sqlFiles.has(path)) ? toRunFor(fields, this.isAnew) : [];
  }

  private readonly isAnew = (path: string): boolean =>
    this.now.files.read(path) !== this.live.files.read(path);

  /** What stands in a file as before came or went for something that was written in another one. */
  private readonly isNews = ({ now, was }: Difference): boolean =>
    this.isAnew((now ?? was)?.text.path ?? "");

  /** What is not as before in one field, but for what stands in the queries `beside`. */
  private of(name: string, beside: readonly string[] = []): Compared {
    const key = [name, ...beside].join("\n");
    const known = this.known.get(key) ?? this.compare(name, beside);
    this.known.set(key, known);
    return known;
  }

  /** What a field is made of, now and in the live version. */
  private named = (name: string): [now: readonly Made[], live: readonly Made[]] => [
    this.now.definitions.named(name),
    this.live.definitions.named(name)
  ];

  private isInBoth = (name: string): boolean => this.named(name).every(({ length }) => length > 0);

  private compare(name: string, beside: readonly string[]): Compared {
    const [all, live] = this.named(name);
    const now = leaveOut(beside, all);
    const [after, before] = [piecesOf(now), piecesOf(live)];
    const came = unusedJoins(after, before).map((piece) => joinAt(piece, false));
    const went = unusedJoins(before, after).map((piece) => joinAt(piece, true));
    // One that is in both finds its rows another way.
    const isGone = (join: JoinOnTrust): boolean => !came.some(({ name: own }) => own === join.name);
    return {
      differences: partingOf(now, live, this.isNews, beside.length > 0),
      joins: [...came, ...went.filter(isGone)]
    };
  }
}

const keyOf = ({ now, was }: Difference): string => `${now?.words}\n${was?.words}`;

/** A field that is not as before. */
interface Read {
  differences: Map<string, Difference>;
  at: Map<Spot, AppReading>;
}

/** What changed in one file is one change to those who read it. */
function grouped(fields: ReadonlyMap<string, Read>, comparison: Comparison): Changed[] {
  const groups = new Map<string, Map<string, Read>>();
  for (const [name, read] of fields) {
    const [nearest] = read.differences.values();
    const path = (nearest?.now ?? nearest?.was)?.text.path ?? "";
    groups.set(path, (groups.get(path) ?? new Map()).set(name, read));
  }
  return [...groups.values()].map((own) => changedOf(own, comparison));
}

/** What is written anew tells the most, then what the most of the fields rest on. */
function mostTelling(fields: Iterable<Read>): Difference[] {
  const all = new Map<string, { difference: Difference; weight: number }>();
  for (const { differences } of fields) {
    for (const [index, [key, difference]] of [...differences].entries()) {
      const { weight } = all.get(key) ?? { weight: difference.now && difference.was ? 1000 : 0 };
      all.set(key, { difference, weight: weight + 1 / (index + 1) });
    }
  }
  return [...all.values()].sort((a, b) => b.weight - a.weight).map(({ difference }) => difference);
}

function changedOf(fields: ReadonlyMap<string, Read>, comparison: Comparison): Changed {
  const mostRead = [...fields].sort(([, a], [, b]) => b.at.size - a.at.size);
  const at = new Map<Spot, Changed["at"][number]>();
  for (const [name, read] of mostRead) {
    for (const [spot, reading] of read.at) {
      const known = at.get(spot) ?? { ...spot, app: nameOf(reading), fields: [] };
      known.fields.push(name);
      at.set(spot, known);
    }
  }
  const why = mostTelling(fields.values()).flatMap((each) => inShort(each) ?? []);
  const names = mostRead.map(([name]) => name);
  const paths = why.map(({ path }) => path);
  return { fields: names, why, at: [...at.values()], runAgain: comparison.toRun(names, paths) };
}

/** What `apps` read of one data model, held against the live one; what `fails` is no number any more. */
function changesFor(
  apps: readonly AppReading[],
  comparison: Comparison,
  fails: ReadonlySet<string>
): Changes {
  const fields = new Map<string, Read>();
  const joins = new Map<string, JoinOnTrust>();
  const add = (question: Question, spot: Spot, reading: AppReading): void => {
    for (const [name, found] of comparison.in(question)) {
      if (fails.has(name)) continue;
      if (found.differences.length === 0) {
        for (const join of found.joins) joins.set(`${join.path} ${join.name}`, join);
        continue;
      }
      const read = fields.get(name) ?? { differences: new Map(), at: new Map() };
      for (const each of found.differences) read.differences.set(keyOf(each), each);
      read.at.set(spot, reading);
      fields.set(name, read);
    }
  };
  for (const reading of apps) {
    for (const { spot, questions } of reading.asked) {
      for (const question of questions) add(question, spot, reading);
    }
  }
  return { changed: grouped(fields, comparison), onTrust: [...joins.values()] };
}

/** The numbers that apps of `now` ask for, and that `live` makes another way. */
export function changesBetween(
  now: Version,
  live: Version,
  engine: Engine,
  fails: ReadonlySet<string>
): Changes {
  const found = now.models.flatMap((model) => {
    const other = sameModel(model, now, live);
    if (!other) return [];
    const comparison = new Comparison(
      { files: now.files, model, definitions: now.definitions(model), engine },
      { files: live.files, model: other, definitions: live.definitions(other), engine }
    );
    const apps = now.apps.filter(({ app }) => modelNear(now.models, app.dir) === model);
    return [changesFor(apps, comparison, fails)];
  });
  return {
    changed: found.flatMap(({ changed }) => changed),
    onTrust: found.flatMap(({ onTrust }) => onTrust)
  };
}

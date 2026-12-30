/**
 * What the platform puts around the fields of a question on its own: the
 * database it is asked in, the filters of its topic, the keys that join the
 * views it names, and how the peers of a thing are picked. A change to one of
 * them moves numbers whose own fields are written as before.
 */

import { fieldsNamedIn, type Question } from "../asks/question.js";
import { type Piece, pieceAt } from "../sql/made.js";
import { isSign, isWord, reaches, sqlTokens } from "../sql/tokens.js";
import {
  askedThrough,
  type DataModel,
  type Entity,
  peersIn,
  putTo,
  type View
} from "./data-model.js";
import type { Definitions } from "./definitions.js";
import type { Engine } from "./engine.js";
import type { Step } from "./lines.js";

/** `is_return eq false`, from `{field: is_return, eq: {value: false}}`. */
const inWords = (value: unknown): string =>
  typeof value === "object" && value !== null
    ? Object.entries(value)
        .map(([key, part]) =>
          /^(?:field|value)$/.test(key) ? inWords(part) : `${key} ${inWords(part)}`
        )
        .join(" ")
    : String(value);

export interface Around {
  pieces: Piece[];
  /** What the platform's SQL says around that of the views, when it reads more than one. Not known when it refuses the question. */
  frame?: string;
  /** What each of these views is joined by. */
  joins: Piece[];
  /** Fields that the question does not name and that decide its rows: the keys of its joins, and what its topic filters by. */
  fields: string[];
}

interface Asked {
  model: DataModel;
  definitions: Definitions;
  engine: Engine;
}

const NOT_JOINED = { frame: "", read: new Set<View>() };

/** What the platform's SQL for a question says around that of the views themselves, and which views it reads. */
function frameOf(
  question: Question,
  { model, engine }: Asked
): { frame?: string; read: ReadonlySet<View> } {
  const answer = engine.ask(model, question);
  if (!("sql" in answer)) return { read: new Set() };
  const views = new Map([...model.views.values()].map((view) => [view.name.toLowerCase(), view]));
  const tokens = sqlTokens(answer.sql);
  const words: string[] = [];
  const read = new Set<View>();
  for (let at = 0; at < tokens.length; at++) {
    let end = reaches(tokens, at) + 1;
    while (isSign(tokens[end], ".")) end += 2;
    const view = isWord(tokens[end], "as") ? views.get(tokens[end + 1]?.text ?? "") : undefined;
    if (view) {
      read.add(view);
      at = end + 1;
    }
    words.push(view?.name ?? tokens[at]?.text ?? "");
  }
  return read.size > 1 ? { frame: words.join(" "), read } : NOT_JOINED;
}

/** The entities that join a view to others; all of its own when what they are part of does. */
function joining(view: View, read: ReadonlySet<View>): Entity[] {
  const others = [...read].filter((each) => each !== view);
  const shared = view.entities.filter(({ name }) => others.some((each) => each.joinsBy.has(name)));
  return shared.length > 0 ? shared : view.entities;
}

/**
 * Nothing at all when the model lacks the topic, a view or the database: nobody
 * can ask the question. `settings` stands for those of the database in the report.
 */
export function around(question: Question, asked: Asked, settings: string): Around | undefined {
  const { model, definitions } = asked;
  const { linesOf } = definitions;
  const pieces: Piece[] = [];
  const joins: Piece[] = [];
  const pieceOf = (about: string, written: string, path: string, ...steps: Step[]): Piece => {
    const text = { path, written, lineAt: () => linesOf(path).at(...steps) };
    return pieceAt({ slot: path, text }, about, sqlTokens(written), written);
  };
  const add = (...piece: Parameters<typeof pieceOf>): number => pieces.push(pieceOf(...piece));
  const topic = putTo(model, question);
  const through = topic && askedThrough(model, topic);
  const database = model.databases.get(through?.datasource ?? "");
  if (!through || !database) return undefined;
  add("database", database.name, through.path, "datasource");
  const inConfig = [model.config, "databases", { named: database.name }] as const;
  add("database", database.type, ...inConfig);
  pieces.push({
    ...pieceOf("database settings", settings, ...inConfig),
    words: database.settings
  });
  for (const filter of topic.filters) {
    add("topic filter", inWords(filter), topic.path, "default_filters");
  }
  const names = new Set(fieldsNamedIn(question).map(({ name }) => name.split(".")[0] ?? ""));
  if (topic.baseView) names.add(topic.baseView);
  const named = [...names].map((name) => model.views.get(name));
  if (named.length > 1 && named.includes(undefined)) return undefined;
  const isJoined = named.length > 1 || named.some((view) => view && view.pointsAt.size > 0);
  const { frame, read } = isJoined ? frameOf(question, asked) : NOT_JOINED;
  const fields = topic.filters.map(({ field }) => String(field));
  for (const view of read) {
    const by = joining(view, read);
    const keys = by.map((each) => {
      return `${each.primary ? "primary" : "foreign"} ${each.name} by ${each.keys.join(" and ")}`;
    });
    joins.push(pieceOf("joined by", [view.name, ...keys].join(", "), view.path, "entities"));
    fields.push(...by.flatMap((each) => each.keys.map((key) => `${view.name}.${key}`)));
  }
  const { owners, group = "" } = peersIn(model, question);
  for (const { view, entity } of owners) {
    if (!Object.hasOwn(entity.groups, group)) continue;
    const steps = ["entities", { named: entity.name }, "cohorts", group] as const;
    add("peers", JSON.stringify(entity.groups[group]), view.path, ...steps);
  }
  return { pieces, frame, joins, fields };
}

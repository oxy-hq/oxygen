/**
 * What the platform refuses a data model for as a whole. It reads all of it
 * before it answers anything, so one view it cannot read, or one key that is
 * not there, keeps all of the new model from its users.
 */

import { posix } from "node:path";
import type { SourceFiles } from "../run/resolve.js";
import {
  type Broken,
  type DataModel,
  list,
  type Topic,
  type View,
  type Written
} from "./data-model.js";
import type { Engine } from "./engine.js";
import { linesIn, type Step } from "./lines.js";
import { type Slip, slipsIn } from "./newer-rules.js";

/** `[sales] Entity 'item' references key …`, `[topic:sales] References unknown view: …` */
const COMPLAINT = /^\[(topic:)?([^\]]+)\] (.*)$/;
const NAME = /'([^']+)'/g;

/** The lists of a view, and what one of each is called. */
const LISTS = { entities: "entity", dimensions: "dimension", measures: "measure" };

/** The platform only says that it cannot read a view: with one entry at a time, it tells which. */
function unreadableIn({ text }: View, engine: Engine): Slip {
  const view = JSON.parse(text) as Written;
  const isReadWith = (own: Written): boolean => {
    const alone = { ...view, entities: [], dimensions: [], measures: [], ...own };
    return canRead("view", JSON.stringify(alone), engine);
  };
  const other = { why: "it is not written the way a view is", at: [] };
  if (!isReadWith({})) return other;
  for (const [key, one] of Object.entries(LISTS)) {
    const entries = view[key];
    if (!Array.isArray(entries)) return { why: `\`${key}\` has to be a list`, at: [key] };
    const at = entries.findIndex((entry) => !isReadWith({ [key]: [entry] }));
    if (at < 0) continue;
    const { name, type } = Object(entries[at]) as { name?: string; type?: string };
    const what = name ? `the ${one} \`${name}\`` : `an entry of \`${key}\``;
    const lacks = name ? "type" : "name and no type: a dash too many, or only a word";
    const why = type ? `of type \`${type}\` cannot be read` : `has no ${lacks}`;
    return { why: `${what} ${why}`, at: [key, at] };
  }
  return other;
}

/** The engine says of a topic what it cannot read: first the key, last a place that is not one of the file. */
function unreadableInTopic({ text }: Topic, engine: Engine): Slip {
  const [said = ""] = engine.complaints([], [{ text }]);
  const why = said.replace(/^.*?>: | at line \d+ column \d+$/g, "");
  return { why: `it cannot be read: ${why}`, at: why.split(/\W/, 1) };
}

/** Any other complaint is about what a file says, not about how it is written. */
const isRead = (complaints: readonly string[]): boolean =>
  !complaints.some((said) => said.startsWith("Failed to parse"));

const complaintsOf = (about: "view" | "topic", text: string, engine: Engine): string[] =>
  about === "view" ? engine.complaints([{ text }]) : engine.complaints([], [{ text }]);

const canRead = (about: "view" | "topic", text: string, engine: Engine): boolean =>
  isRead(complaintsOf(about, text, engine));

/** What the platform wants to find behind the keys that no question needs. */
const WANTED: Record<string, string> = {
  label: "a text",
  description: "a text",
  samples: "a list of texts",
  synonyms: "a list of texts",
  meta: "a list of texts under each of its names"
};

/** Takes words for people out of a file until it can be read: the last ones kept it from that. */
function wordsIn(whole: string, canBeRead: (text: string) => boolean): Slip | undefined {
  if (canBeRead(whole)) return undefined;
  const file = JSON.parse(whole) as Written;
  const entries = Object.keys(LISTS).flatMap((within) =>
    list(file[within]).map((own) => ({ own, within }))
  );
  for (const { own, within } of [{ own: file, within: "" }, ...entries]) {
    for (const key of Object.keys(WANTED).filter((each) => each in own)) {
      delete own[key];
      if (!canBeRead(JSON.stringify(file))) continue;
      const named = String(own.name);
      const of = within === "" ? "" : ` of \`${named}\``;
      const at = within === "" ? [key] : [within, { named }, key];
      return { why: `\`${key}\`${of} has to be ${WANTED[key]}`, at };
    }
  }
  return undefined;
}

type LinesOf = ReturnType<typeof linesIn>;

const filesOf = ({ views, topics }: DataModel) => [
  ...[...views.values()].map((each) => ({ ...each, about: "view" as const })),
  ...[...topics.values()].map((each) => ({ ...each, about: "topic" as const }))
];

/** The views and topics that every question can be put to, with words for people that nobody can read. */
function misspeltIn(model: DataModel, linesOf: LinesOf, engine: Engine): Broken[] {
  const whole = (list: Iterable<{ whole: string }>) =>
    [...list].map((each) => ({ text: each.whole }));
  const [views, topics] = [model.views.values(), model.topics.values()];
  if (isRead(engine.complaints(whole(views), whole(topics)))) return [];
  return filesOf(model).flatMap(({ about, name, path, text, whole }) => {
    if (!canRead(about, text, engine)) return [];
    const fault = wordsIn(whole, (each) => canRead(about, each, engine));
    return fault
      ? [{ about, name, path, line: linesOf(path).at(...fault.at), why: fault.why }]
      : [];
  });
}

const UNREAD = /^Failed to parse [^>]*>: (.*?)(?: at line (\d+) column .*)?$/;
/** What the engine says where the platform takes more: a number for a text, `avg`, and a topic without views. */
const TAKEN = /did not match any variant|^missing field `views`/;

/** In plain words, what the engine finds where nobody sees anything. */
function unseenIn(line: string): string | undefined {
  if (line.startsWith("\uFEFF")) return "a byte order mark, which nobody sees, starts the file";
  return /^ *\t/.test(line) ? "a tab starts the line, where only spaces can stand" : undefined;
}

/** Files with a tab on an empty line and the like: they can be read here, and the platform refuses them. */
function unreadIn(model: DataModel, files: SourceFiles, engine: Engine): Broken[] {
  const told = new Set([...model.broken, ...model.misspelt].map(({ path }) => path));
  return filesOf(model).flatMap(({ about, name, path }) => {
    const text = files.read(path) ?? "";
    const [, said, at] = UNREAD.exec(complaintsOf(about, text, engine)[0] ?? "") ?? [];
    if (!said || told.has(path)) return [];
    const line = at ? Number(at) : undefined;
    const unseen = unseenIn(text.split("\n")[(line ?? 1) - 1] ?? "");
    if (!unseen && TAKEN.test(said)) return [];
    return [{ about, name, path, line, why: unseen ?? `it cannot be read: ${said}` }];
  });
}

/** What only the platform's own engine finds wrong, in views that every question can be put to. */
const slippedIn = (model: DataModel, linesOf: LinesOf): Broken[] =>
  slipsIn(model).map(({ view: { name, path }, slip: { why, at } }) => ({
    about: "view",
    name,
    path,
    line: linesOf(path).at(...at),
    why
  }));

/** The way to what a complaint about a view names. */
function stepsTo({ measures, dimensions, entities }: View, named: string): Step[] {
  if (measures.has(named)) return ["measures", { named }];
  if (dimensions.has(named)) return ["dimensions", { named }];
  return entities.some(({ name }) => name === named) ? ["entities", { named }] : [];
}

/** Takes what the platform refuses out of a model, and into its list of what is broken. */
export function setAside(model: DataModel, files: SourceFiles, engine: Engine): void {
  const { dir, views, topics, broken, misspelt } = model;
  const linesOf = linesIn(files);
  const add = (about: "view" | "topic", name: string, path: string, { why, at }: Slip): void => {
    broken.push({ about, name, path, line: linesOf(path).at(...at), why });
    (about === "view" ? views : topics).delete(name);
  };
  const badViews = [...views.values()].filter(({ text }) => !canRead("view", text, engine));
  for (const view of badViews) add("view", view.name, view.path, unreadableIn(view, engine));
  const badTopics = [...topics.values()].filter(({ text }) => !canRead("topic", text, engine));
  for (const topic of badTopics) {
    add("topic", topic.name, topic.path, unreadableInTopic(topic, engine));
  }
  misspelt.push(...misspeltIn(model, linesOf, engine), ...slippedIn(model, linesOf));
  const gone = broken.flatMap(({ about, name }) => (about === "view" ? [name] : []));
  for (const said of engine.complaints(views.values(), topics.values())) {
    const [, isTopic, name = "", what = said] = COMPLAINT.exec(said) ?? [];
    const named = [...what.matchAll(NAME)].map(([, each = ""]) => each);
    const why = what.charAt(0).toLowerCase() + what.slice(1).replace(NAME, "`$1`");
    const [view, topic] = [views.get(name), topics.get(name)];
    if (isTopic && topic) {
      // A view that is gone for a fault of its own is no fault of the topics that name it.
      if (named.some((each) => gone.includes(each))) continue;
      add("topic", name, topic.path, {
        why,
        at: [what.startsWith("base") ? "base_view" : "views"]
      });
    } else if (view) {
      add("view", name, view.path, { why, at: stepsTo(view, named[0] ?? "") });
    } else {
      broken.push({ about: "model", name: "", path: posix.join(dir, "semantics"), why });
    }
  }
  broken.push(...unreadIn(model, files, engine));
}

/**
 * A question to the data model, as an app sends it: what it names. What it
 * compares with is left out, since no value makes a field exist.
 */

import type { Machine } from "../run/machine.js";
import { getMember } from "../run/members.js";
import { isUnknown, Unknown } from "../run/unknown.js";

export interface Question {
  /** `""` when it compares with peers: that is asked of no topic. */
  topic: string;
  dimensions: string[];
  measures: string[];
  times: { dimension: string; granularity?: string }[];
  filters: { field: string; op: string }[];
  /** The fields its rows are sorted by; absent when it names none. */
  sorted?: string[];
  /** Set when each thing of a kind is held against others of that kind. */
  peers?: Peers;
}

export interface Peers {
  /** The kind: `shop`. `""` when that, or the group, could not be told. */
  entity: string;
  /** Which others are its peers, by a name in the data model; the usual ones of the number when absent. */
  group?: string;
}

export interface Named {
  /** `view.field`. */
  name: string;
  /** What it must be; a filter takes either. */
  kind: "dimension" | "measure" | "either";
  /** The app names no view with it, and the platform puts the topic's name there. */
  isBare?: true;
}

/** Every field a question names. One without a view is the topic's own. */
export function fieldsNamedIn(question: Question): Named[] {
  const at = (name: string): Pick<Named, "name" | "isBare"> =>
    name.includes(".") ? { name } : { name: `${question.topic}.${name}`, isBare: true };
  return [
    ...question.dimensions.map((name) => ({ name, kind: "dimension" as const })),
    ...question.measures.map((name) => ({ name, kind: "measure" as const })),
    ...question.times.map(({ dimension }) => ({ ...at(dimension), kind: "dimension" as const })),
    ...question.filters.map(({ field }) => ({ ...at(field), kind: "either" as const }))
  ];
}

export interface Heard {
  /** Absent when not even one field of it is known. */
  question?: Question;
  /** What could not be told of its topic and its fields. */
  unsure: Unknown[];
  /** What could not be told of the rest: filters, dates. */
  vague: Unknown[];
}

/** The items of a list, the unknown ones put into `unsure`. */
function known(value: unknown, unsure: Unknown[]): unknown[] {
  if (isUnknown(value)) unsure.push(value);
  if (!Array.isArray(value)) return [];
  unsure.push(...value.filter(isUnknown));
  return value.filter((item) => !isUnknown(item));
}

const isText = (value: unknown): value is string => typeof value === "string";

/** Reads what is handed to the data model. */
export function hear(request: unknown, machine: Machine): Heard {
  if (typeof request !== "object" || request === null) return { unsure: [], vague: [] };
  const unsure: Unknown[] = [];
  const vague: Unknown[] = [];
  const names = (part: string): string[] => [
    ...new Set(known(getMember(request, part, machine), unsure).filter(isText))
  ];
  /** The entries of a list of objects that say which field they are about. */
  const entries = (part: string, keys: string[], more: string[]): [string, unknown][] =>
    known(getMember(request, part, machine), vague).flatMap((item): [string, unknown][] => {
      if (item === null || typeof item !== "object") return [];
      const first = (from: string[]): unknown =>
        from.map((key) => getMember(item, key, machine)).find((value) => value !== undefined);
      const field = first(keys);
      if (isUnknown(field)) vague.push(field);
      return isText(field) ? [[field, first(more)]] : [];
    });
  const topic = getMember(request, "topic", machine);
  if (!isText(topic)) unsure.push(isUnknown(topic) ? topic : new Unknown());
  const question: Question = {
    topic: isText(topic) ? topic : "",
    dimensions: names("dimensions"),
    measures: names("measures"),
    times: entries("time_dimensions", ["dimension", "field"], ["granularity"]).map(
      ([dimension, granularity]) => ({ dimension, ...(isText(granularity) && { granularity }) })
    ),
    filters: entries("filters", ["field"], ["op", "operator"]).map(([field, op]) => ({
      field,
      op: isText(op) ? op : "eq"
    }))
  };
  const sorted = ["orders", "order"].flatMap((part) => entries(part, ["field"], []));
  if (sorted.length > 0) question.sorted = sorted.map(([field]) => field);
  const asks = question.dimensions.length + question.measures.length + question.times.length > 0;
  return { ...(asks && question.topic && { question }), unsure, vague };
}

/** Reads what is handed to the comparison of each shop, or other thing, with its peers. */
export function hearPeers(request: unknown, machine: Machine): Heard {
  if (typeof request !== "object" || request === null) return { unsure: [], vague: [] };
  const [measure, dimension, entity, cohort] = [
    "measure",
    "time_dimension",
    "entity",
    "cohort"
  ].map((part) => getMember(request, part, machine));
  const heard = {
    unsure: [measure, dimension].filter(isUnknown),
    vague: [entity, cohort].filter(isUnknown)
  };
  if (!isText(measure)) return heard;
  const question: Question = {
    topic: "",
    dimensions: [],
    measures: [measure],
    times: [],
    // Of all days it takes those of one period.
    filters: isText(dimension) ? [{ field: dimension, op: "in_date_range" }] : [],
    peers: {
      entity: isText(entity) && !isUnknown(cohort) ? entity : "",
      // It may be named with its kind: `shop.same_size`.
      ...(isText(cohort) && { group: cohort.slice(cohort.indexOf(".") + 1) })
    }
  };
  return { ...heard, question };
}

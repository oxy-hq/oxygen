/**
 * Reading, writing and calling the parts of a value.
 *
 * Only the language's own lists, texts, maps and numbers are run for real.
 * They are handed unknowns with care: a list that may hold anything does not
 * "not include" a name.
 */

import { GivenUp, type Machine, Thrown } from "./machine.js";
import { isUnknown, open, restOf, Unknown, Unreadable, unknownOf } from "./unknown.js";

type Callable = (this: unknown, ...args: unknown[]) => unknown;

/** Which part of an unknown is read when the name of the part is unknown too. */
export const ANY = Symbol("any part");

/** More than this many ways to go is as good as not knowing. */
const MOST = 48;

/** Names that lead from a value into JavaScript itself. */
const CLOSED = new Set(
  "constructor prototype caller arguments __proto__ __defineGetter__ __defineSetter__ __lookupGetter__ __lookupSetter__".split(
    " "
  )
);

const isBuiltIn = (value: unknown): value is object =>
  typeof value !== "object" ||
  Array.isArray(value) ||
  value instanceof Map ||
  value instanceof Set ||
  value instanceof RegExp;

const isMissing = (value: unknown): value is null | undefined =>
  value === null || value === undefined;

/** One of `values`, each in its turn. */
export function oneOf(values: readonly unknown[], machine: Machine): unknown {
  return values.length > MOST ? unknownOf(values) : values[machine.pick(values.length)];
}

/** A part of `object` that nobody knows the name of. */
function anyMember(object: object, machine: Machine): unknown {
  const values = object instanceof Map ? [...object.values()] : Object.values(object);
  const rest = restOf(object);
  return oneOf(rest ? [...values, rest.part(ANY)] : values, machine);
}

export function getMember(object: unknown, key: unknown, machine: Machine): unknown {
  if (isUnknown(object)) return object.part(isUnknown(key) ? ANY : key);
  if (isMissing(object)) throw new Thrown("nothing to read from");
  if (isUnknown(key)) return typeof object === "object" ? anyMember(object, machine) : key;
  // Made a text once and for all: a key can be an object that says something else every time.
  const name = String(key);
  if (CLOSED.has(name)) return new Unknown();
  const value = (object as Record<string, unknown>)[name];
  if (typeof object === "function") return partOfFunction(object, name);
  if (Object.hasOwn(object, name)) return value;
  if (!isBuiltIn(object)) {
    return restOf(object)?.part(name) ?? (value === undefined ? undefined : new Unknown());
  }
  if (typeof value !== "function") return value;
  return (...args: unknown[]) => callMember(object, name, args, machine);
}

/** What was put on a function. Its own name and what every function has are not told here. */
const partOfFunction = (fn: object, name: string): unknown =>
  Object.hasOwn(fn, name) && !/^(?:name|length)$/.test(name)
    ? Reflect.get(fn, name)
    : new Unknown();

export function setMember(object: unknown, key: unknown, value: unknown): void {
  if (isUnknown(object)) return;
  if (isMissing(object)) throw new Thrown("nothing to set a part of");
  if (typeof object !== "object" && typeof object !== "function") return;
  const name = isUnknown(key) ? undefined : String(key);
  if (name === undefined) open(object, unknownOf([key, value]));
  else if (!CLOSED.has(name)) Reflect.set(object, name, value);
}

export function removeMember(object: unknown, key: unknown): void {
  if (typeof object !== "object" || isMissing(object) || isUnknown(object) || isUnknown(key))
    return;
  Reflect.deleteProperty(object, key as string);
}

/** Calls `fn` with what it is given; an unknown function gives an unknown. */
export function callValue(fn: unknown, args: unknown[], machine: Machine, self?: unknown): unknown {
  if (isUnknown(fn)) return unknownOf([fn, ...args]);
  if (typeof fn !== "function") throw new Thrown("not a function");
  return machine.deeper(() => guarded(fn as Callable, self, args));
}

const NOT_THE_SOURCE = [Thrown, GivenUp, Unreadable, RangeError];

/** Runs a function of JavaScript's own: what that throws, the source throws. */
export function guarded(fn: Callable, self: unknown, args: unknown[]): unknown {
  try {
    return fn.apply(self, args);
  } catch (error) {
    throw NOT_THE_SOURCE.some((kind) => error instanceof kind) ? error : new Thrown(error);
  }
}

export function callMember(
  object: unknown,
  key: unknown,
  args: unknown[],
  machine: Machine
): unknown {
  if (isUnknown(object) || isUnknown(key)) return unknownOf([object, key, ...args]);
  // A promise is its answer: what waits for it goes on with it.
  if (key === "then") return callValue(args[0], [object], machine);
  if (key === "catch" || key === "finally") return object;
  if (isMissing(object)) throw new Thrown("nothing to call a part of");
  if (typeof object === "function" && (key === "call" || key === "apply")) {
    const [self, ...given] = args;
    return callValue(object, key === "call" ? given : itemsGiven(given[0]), machine, self);
  }
  const name = String(key);
  return isBuiltIn(object) && typeof object !== "function" && !CLOSED.has(name)
    ? callBuiltIn(object, name, args, machine)
    : callValue(getMember(object, name, machine), args, machine, object);
}

const itemsGiven = (list: unknown): unknown[] => (Array.isArray(list) ? list : []);

/** Calls that only put their arguments somewhere, so that an unknown one does no harm. */
const CARRIES = new Set("push unshift splice concat fill with set add".split(" "));

function callBuiltIn(object: object, name: string, args: unknown[], machine: Machine): unknown {
  const careful = Array.isArray(object) && LISTS.get(name);
  if (careful) return careful(object, args, machine);
  const method = (object as unknown as Record<string, unknown>)[name];
  if (typeof method !== "function") throw new Thrown("not a function");
  if (object instanceof Map || object instanceof Set) {
    if (name === "has") return holds([...object.keys()], args[0]);
    if (name === "get" && isUnknown(args[0])) return oneOf([...object.values()], machine);
  }
  if (args.some(isUnknown) && !CARRIES.has(name)) return unknownOf(args);
  const given = guarded(method as Callable, object, args);
  return isReader(given) ? [...given] : given;
}

/** `map.values()` and its like give their items one by one; here they are a list at once. */
const isReader = (value: unknown): value is Iterable<unknown> =>
  typeof value === "object" && value !== null && "next" in value && Symbol.iterator in value;

/** What the function handed to `list.some(…)` and its like says of each item. */
const answersFor = (list: unknown[], [test]: unknown[], machine: Machine): unknown[] =>
  list.map((item, at) => callValue(test, [item, at, list], machine));

/** Whether a list holds `wanted`; nobody knows when it is not seen but may be there. */
function holds(list: unknown[], wanted: unknown): unknown {
  if (isUnknown(wanted)) return unknownOf([wanted]);
  return list.includes(wanted) || (list.some(isUnknown) ? unknownOf(list) : false);
}

/** Whether one of the answers is yes. */
function anyYes(answers: unknown[]): unknown {
  if (answers.some((answer) => !isUnknown(answer) && answer)) return true;
  return answers.some(isUnknown) ? unknownOf(answers) : false;
}

const opposite = (answer: unknown): unknown => (isUnknown(answer) ? answer.not() : !answer);

type Careful = (list: unknown[], args: unknown[], machine: Machine) => unknown;

const LISTS = new Map<string, Careful>(
  Object.entries({
    /** An item that only may stay, stays: too many names are better than too few. */
    filter: (list, args, machine) => {
      if (isUnknown(args[0])) return [...list];
      const answers = answersFor(list, args, machine);
      return list.filter((_, at) => answers[at]);
    },
    find: (list, args, machine) => {
      const answers = answersFor(list, args, machine);
      const certain = answers.findIndex((answer) => !isUnknown(answer) && answer);
      const upTo = certain === -1 ? list.length : certain + 1;
      const fitting = list.slice(0, upTo).filter((_, at) => answers[at]);
      return fitting.length > 0 ? oneOf(fitting, machine) : undefined;
    },
    some: (list, args, machine) => anyYes(answersFor(list, args, machine)),
    every: (list, args, machine) => opposite(anyYes(answersFor(list, args, machine).map(opposite))),
    sort: (list, [compare], machine) => {
      if (list.some(isUnknown) || isUnknown(compare)) return list;
      const compared = (a: unknown, b: unknown): number => {
        const order = callValue(compare, [a, b], machine);
        return isUnknown(order) ? 0 : Number(order);
      };
      return list.sort(compare ? compared : undefined);
    },
    slice: (list, args) =>
      args.some(isUnknown) ? [...list] : list.slice(...(args as [number, number])),
    includes: (list, [wanted]) => holds(list, wanted),
    /** `map.values()` is a list here, see below: nobody knows how much of it was read. */
    next: () => new Unknown()
  })
);

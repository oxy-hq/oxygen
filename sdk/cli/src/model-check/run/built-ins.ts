/**
 * What a source file finds there without writing it: the language's own
 * objects, and the few functions of packages that decide what a screen asks.
 *
 * Nothing here reaches the machine this runs on. A name that is not in this
 * list (`window`, `Date`) is simply unknown, and so is whatever `fetch` brings.
 */

import { type Machine, Thrown } from "./machine.js";
import { ANY, callValue, setMember } from "./members.js";
import { itemsOf } from "./patterns.js";
import { isUnknown, open, restOf, Unknown, unknownOf, unknownsIn } from "./unknown.js";

/** `{ ...from }`: what is known of `from`, and the word that there may be more. */
export function spreadInto(made: object, from: unknown): void {
  if (isUnknown(from)) open(made, from);
  else if (typeof from === "object" && from !== null) Object.assign(made, from);
}

/** A copy that nothing else holds, of what JSON can say. */
function copyOf(value: unknown): unknown {
  if (isUnknown(value) || typeof value !== "object" || value === null) return value;
  if (Array.isArray(value)) return value.map(copyOf);
  const made: Record<string, unknown> = {};
  for (const [key, part] of Object.entries(value)) {
    if (part !== undefined && typeof part !== "function") made[key] = copyOf(part);
  }
  const rest = restOf(value);
  if (rest) open(made, rest);
  return made;
}

/** What a JSON text says, unknown parts and all. */
export function readJson(text: unknown): unknown {
  if (!isUnknown(text)) return JSON.parse(String(text));
  return text.hints.json ? copyOf(text.hints.json.value) : unknownOf([text]);
}

function writeJson(value: unknown): unknown {
  const unknowns = unknownsIn(value);
  if (unknowns.length === 0) return JSON.stringify(value);
  return unknownOf(unknowns, { json: { value: copyOf(value) } });
}

/** Lists what an object holds, with one unknown more when it may hold more. */
const listing =
  (of: (value: object) => unknown[], more: (rest: Unknown) => unknown) =>
  (value: unknown): unknown => {
    if (isUnknown(value)) return unknownOf([value]);
    if (value === null || value === undefined) throw new Thrown("nothing to list");
    const rest = restOf(Object(value) as object);
    return rest ? [...of(Object(value)), more(rest.part(ANY))] : of(Object(value));
  };

function fromEntries(entries: unknown): unknown {
  if (isUnknown(entries)) return unknownOf([entries]);
  const made = {};
  for (const entry of itemsOf(entries)) {
    const [key, value] = isUnknown(entry) ? [entry, entry] : (entry as unknown[]);
    setMember(made, key, value);
  }
  return made;
}

function assignTo(target: unknown, ...from: unknown[]): unknown {
  if (isUnknown(target) || typeof target !== "object" || target === null) return target;
  for (const each of from) spreadInto(target, each);
  return target;
}

/** Functions that are called with `new`, and what that makes. */
const MADE_BY_NEW = new Set<unknown>();

function madeByNew(make: (items?: unknown) => unknown): unknown {
  const made = (items?: unknown): unknown => (isUnknown(items) ? unknownOf([items]) : make(items));
  MADE_BY_NEW.add(made);
  return made;
}

export const isMadeByNew = (callee: unknown): boolean => MADE_BY_NEW.has(callee);

const itself = (value: unknown): unknown => value;

const fetched = (): unknown => new Unknown();

/** Whether `value` is the browser's own `fetch`. */
export const isFetch = (value: unknown): boolean => value === fetched;

/** An object of the language's: what is not listed of it is unknown, and so is what calling it gives. */
const listed = (parts: object): unknown => Object.assign(() => new Unknown(), parts);

const globalsFor = (machine: Machine): Record<string, unknown> => ({
  undefined,
  fetch: fetched,
  // Turning an unknown into a text keeps what is known of it.
  String: (...given: unknown[]) =>
    isUnknown(given[0]) ? given[0] : String(...(given as [unknown])),
  Boolean: (value: unknown) => (isUnknown(value) ? value : Boolean(value)),
  JSON: listed({ stringify: writeJson, parse: readJson }),
  Object: listed({
    keys: listing(Object.keys, itself as (rest: Unknown) => unknown),
    values: listing(Object.values, itself as (rest: Unknown) => unknown),
    entries: listing(Object.entries, (rest) => [rest, rest]),
    assign: assignTo,
    fromEntries,
    freeze: itself
  }),
  Array: listed({
    isArray: (value: unknown) => (isUnknown(value) ? unknownOf([value]) : Array.isArray(value)),
    from: (value: unknown, fn?: unknown) => {
      if (isUnknown(value)) return unknownOf([value]);
      const items = Array.from(value as ArrayLike<unknown>);
      return fn ? items.map((item, at) => callValue(fn, [item, at], machine)) : items;
    }
  }),
  Map: madeByNew((entries) => new Map(entries as [unknown, unknown][])),
  Set: madeByNew((items) => new Set(items as unknown[])),
  Promise: listed({ resolve: itself, all: itself })
});

/** The value of a name that no file declares. Asked twice, it is the same unknown. */
export function globalValue(name: string, machine: Machine): unknown {
  const globals = machine.once(globalsFor, () => globalsFor(machine));
  if (!Object.hasOwn(globals, name)) globals[name] = new Unknown();
  return globals[name];
}

const ask = (): unknown => new Unknown();

/** Whether calling `value` sends its first argument to the data model. */
export const isAsk = (value: unknown): boolean => value === ask;

const askPeers = (): unknown => new Unknown();

/** Whether calling `value` asks the data model how things of one kind stand beside their peers. */
export const isPeersAsk = (value: unknown): boolean => value === askPeers;

/** The platform's client for that. */
const peerClient = (): unknown => ({ resolve: askPeers });
MADE_BY_NEW.add(peerClient);

/** React's hooks run once, as when the screen opens. */
function react(machine: Machine): Record<string, unknown> {
  const call = (fn: unknown): unknown => callValue(fn, [], machine);
  /** What a screen keeps for itself: anything, or what it starts with. */
  const state = (first: unknown): unknown => {
    if (machine.state === "any") return new Unknown();
    return typeof first === "function" ? call(first) : first;
  };
  return {
    useMemo: call,
    useCallback: itself,
    useState: (first: unknown) => [state(first), new Unknown()],
    useReducer: (_: unknown, first: unknown) => [state(first), new Unknown()],
    useRef: (current: unknown) => ({ current }),
    useDeferredValue: itself,
    useEffectEvent: itself,
    memo: itself,
    forwardRef: itself,
    lazy: (load: unknown) => {
      const module = call(load);
      return isUnknown(module) ? module : (module as { default?: unknown }).default;
    }
  };
}

/** What a file gets when it imports from the package `name`: by the names it imports. */
export function packageExports(name: string, machine: Machine): Record<string, unknown> {
  const isPlatform = /^@oxy-hq\/sdk(\/|$)/.test(name);
  if (name !== "react" && !isPlatform) return {};
  const all: Record<string, unknown> = isPlatform
    ? { useSemanticQuery: ask, fetchSemanticQuery: ask, PeerCohortClient: peerClient }
    : react(machine);
  open(all, new Unknown());
  return { ...all, default: all };
}

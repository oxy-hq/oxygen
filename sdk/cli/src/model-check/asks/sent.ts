/** What one call sends away from the page, and where to. */

import { isAsk, isFetch, isPeersAsk, readJson } from "../run/built-ins.js";
import { evaluate } from "../run/evaluate.js";
import { getMember } from "../run/members.js";
import { now, type Scope } from "../run/scope.js";
import { HOLE, isUnknown, Unknown } from "../run/unknown.js";
import type { Node } from "../source.js";
import type { Names } from "./names.js";
import { givenAt, lastName, type Place } from "./places.js";

export type Sent =
  /**
   * To the data model: for rows, or for how things of one kind stand beside their peers.
   * What it asks there may be more than anybody can work out.
   */
  | { to: "model" | "peers"; request: () => unknown }
  /** The address is not known here. */
  | { to: "somewhere"; address: Unknown };

/** Functions that leave the page, whatever else an app calls them. */
export const ASKING = ["fetch", "useSemanticQuery", "fetchSemanticQuery"];
/** The parts of an object that may leave the page. Which of them do is told by what they are. */
const PARTS = ["query", "resolve"];

/** The names of all calls that may leave the page. */
export const sendingIn = (names: Names): string[] => [...names.with(ASKING), ...PARTS];

/** `sdk.useSemanticQuery(…)`, or a hook that is kept in an object. */
const isHeld = (callee: Node): boolean =>
  callee.type === "MemberExpression" && !/^(?:fetch|query|resolve)$/.test(lastName(callee) ?? "");

/** `ctx.semantic.query(…)`: how an app's own function asks. */
const isServerAsk = (callee: Node): boolean =>
  callee.type === "MemberExpression" &&
  lastName(callee) === "query" &&
  lastName(callee.object) === "semantic";

/** `client.resolve(…)`: how the platform's client asks for a comparison with peers, and what a promise is made with. */
const mayAskPeers = (callee: Node): boolean =>
  callee.type === "MemberExpression" && lastName(callee) === "resolve";

/** `window.fetch(…)`. */
const isWindowFetch = (callee: Node): boolean =>
  callee.type === "MemberExpression" &&
  lastName(callee) === "fetch" &&
  /^(?:window|globalThis|self)$/.test(lastName(callee.object) ?? "");

/** Whether a call may leave the page, as far as its words tell. */
export function maySend({ node }: Place): boolean {
  if (node.type !== "CallExpression") return false;
  const { callee } = node;
  if (callee.type === "Identifier" || isHeld(callee)) return true;
  return isServerAsk(callee) || isWindowFetch(callee) || mayAskPeers(callee);
}

const MODEL = /\/semantic(?:-query)?(?:[?\0]|$)/;
const PEERS = /\/semantic\/cohort(?:[?\0]|$)/;

/** Where an address leads: `undefined` when it is certainly not the data model. */
function destination(address: unknown): Sent["to"] | undefined {
  const text = isUnknown(address) ? address.hints.text : String(address);
  if (text === undefined) return "somewhere";
  if (MODEL.test(text)) return "model";
  if (PEERS.test(text)) return "peers";
  // `${base}${path}`: the end, which decides, is the part nobody knows.
  const isOpen = text.endsWith(HOLE) && !/\/fn\/|\/query\0$/.test(text);
  return isOpen ? "somewhere" : undefined;
}

/** What the body of a `fetch` asks for: nothing that can be told when it is no JSON. */
function requestIn(options: unknown, { machine }: Scope): unknown {
  try {
    return readJson(options && getMember(options, "body", machine));
  } catch (error) {
    if (error instanceof SyntaxError) return undefined;
    throw error;
  }
}

/** What `client.resolve(…)` asks, when the client is the platform's own or was handed to the function. */
function sentByClient(callee: Node, called: unknown, request: () => unknown): Sent | undefined {
  const isOwn = callee.type === "MemberExpression" && lastName(callee.object) === "peerCohort";
  if (isOwn || isPeersAsk(called)) return { to: "peers", request };
  return isUnknown(called) ? { to: "somewhere", address: called } : undefined;
}

/** What the call at `place` sends to the data model, or may send there. */
export function sentAt(place: Place, scope: Scope): Sent | undefined {
  const { node } = place;
  if (node.type !== "CallExpression") return undefined;
  const { callee } = node;
  const called = evaluate(callee, scope);
  const given = givenAt(place, scope);
  if (isServerAsk(callee) || isAsk(called)) return { to: "model", request: () => now(given[0]) };
  if (mayAskPeers(callee)) return sentByClient(callee, called, () => now(given[0]));
  if (!isWindowFetch(callee) && !isFetch(called)) return undefined;
  const address = now(given[0]);
  const to = destination(address);
  if (to === "somewhere") return { to, address: isUnknown(address) ? address : new Unknown() };
  return to && { to, request: () => requestIn(now(given[1]), scope) };
}

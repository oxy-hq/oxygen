/**
 * From every call that sends something away, back to the calls that decide
 * what it says.
 *
 * An app rarely writes its questions where they are sent: a hook sends what a
 * screen hands it. When a call sends something it was handed itself, whoever
 * calls the function around it is asked instead, until the question is known
 * or nobody is left to ask.
 */

import { evaluate } from "../run/evaluate.js";
import { originOf, scopeOfCall } from "../run/functions.js";
import type { Machine } from "../run/machine.js";
import type { Scope } from "../run/scope.js";
import type { FunctionNode, Node } from "../source.js";
import type { Callers } from "./callers.js";
import { calleeOf, givenAt, type Place, scopeAt, scopeWithin } from "./places.js";
import { fieldsNamedIn, type Heard, hear, hearPeers, type Question } from "./question.js";
import { type Sent, sentAt } from "./sent.js";

/** A call, and inside the function it calls the next one, down to the one that sends. */
interface Way extends Place {
  next?: { way: Way; owner: number };
}

/** A place in an app that asks the data model, and all it can ask there. */
export interface Asked {
  place: Place;
  questions: Question[];
  /** Some of what it asks could not be told from the source. */
  partly: boolean;
}

/** Longer than any way in a real app: a sign that functions call each other in a circle. */
const LONGEST = 12;

function sentOn(way: Way, scope: Scope): Sent | undefined {
  const { next } = way;
  if (!next) return sentAt(way, scope);
  const { around, module } = next.way;
  const owner = around[next.owner] as FunctionNode;
  const origin = originOf(evaluate(calleeOf(way.node), scope));
  const outside =
    origin?.node === owner
      ? origin.scope
      : scopeWithin({ around: around.slice(0, next.owner), node: way.node }, 1, module.scope);
  const called = scopeOfCall(owner, outside, givenAt(way, scope), undefined);
  return sentOn(next.way, scopeWithin(next.way, next.owner + 1, called));
}

/** Two questions are the same when they name the same; what they compare with may differ. */
const nameOf = (question: Question): string => JSON.stringify(question);

const different = (questions: readonly Question[]): Question[] => [
  ...new Map(questions.map((question) => [nameOf(question), question])).values()
];

interface Told {
  questions: Question[];
  /** What it sends was handed to these functions. */
  needs: Set<Node>;
  /** Something of the topic or the fields is not known. */
  unsure: boolean;
  /** It may ask the data model at all. */
  asks: boolean;
  /** No way through the source led to its end. */
  lost: boolean;
}

/** How many different names the questions have in them. */
const namesIn = (questions: readonly Question[]): number =>
  new Set(questions.flatMap((each) => [each.topic, ...fieldsNamedIn(each).map(({ name }) => name)]))
    .size;

function listen(way: Way, machine: Machine): Told {
  let asks = false;
  const { found, cut } = machine.everyWay((): Heard | undefined => {
    const sent = sentOn(way, scopeAt(way));
    if (sent?.to === "somewhere") return { unsure: [sent.address], vague: [] };
    // This much is certain, even when nobody can work out what it asks.
    asks ||= sent !== undefined;
    return sent && (sent.to === "peers" ? hearPeers : hear)(sent.request(), machine);
  });
  const told = found.filter((each) => each !== undefined);
  const unknown = told.flatMap(({ unsure, vague }) => [...unsure, ...vague]);
  const questions = told.flatMap(({ question }) => question ?? []);
  // Each choice was taken alone before any two together, so when the later half
  // of the ways names nothing new, those left out have nothing to add.
  const isCut = cut && namesIn(questions.slice(0, questions.length / 2)) < namesIn(questions);
  return {
    questions: different(questions),
    needs: new Set(unknown.flatMap(({ from }) => [...from])),
    asks,
    unsure: isCut || told.some(({ unsure }) => unsure.length > 0),
    lost: found.length === 0
  };
}

export class Follower {
  /** Those of the files `aside` that ask the data model. */
  readonly unreached = new Set<string>();
  private readonly machine: Machine;
  private readonly callers: Callers;
  private readonly aside: Callers;
  private readonly asked = new Map<Node, Asked>();

  /** Nothing leads to the files `aside`: of them it only tells which ones ask. */
  constructor(machine: Machine, callers: Callers, aside: Callers) {
    this.machine = machine;
    this.callers = callers;
    this.aside = aside;
  }

  /** Everything found, a place once however many ways lead on from it. */
  found(): Asked[] {
    return [...this.asked.values()];
  }

  /** `certain` says that what is called here is known to ask the data model. */
  follow(way: Way, certain = false, length = 1): void {
    const told = listen(way, this.machine);
    const asks = told.asks || (certain && told.lost);
    const { path } = way.module;
    const isAside = this.aside.paths.includes(path);
    if (isAside && asks) this.unreached.add(path);
    if (told.needs.size > 0 && length < LONGEST) {
      const callers = isAside ? [] : this.callersOf(way, told.needs, this.callers);
      const others = this.callersOf(way, told.needs, this.aside);
      for (const caller of [...callers, ...others]) this.follow(caller, asks, length + 1);
      if (callers.length > 0) return;
    }
    if (isAside || !asks || this.isUnused(way, told)) return;
    const first = told.unsure ? this.whenItOpens(way) : [];
    this.keep(way, [...told.questions, ...first], told.unsure);
  }

  /** What a screen asks when it opens, where what it may ask later is not known. */
  private whenItOpens(way: Way): Question[] {
    this.machine.state = "first";
    const { questions } = listen(way, this.machine);
    this.machine.state = "any";
    return questions;
  }

  /** The calls, among `callers`, of the closest function around that was handed what is missing. */
  private callersOf(way: Way, needs: ReadonlySet<Node>, callers: Callers): Way[] {
    for (let at = way.around.length - 1; at > 0; at -= 1) {
      const node = way.around[at] as Node;
      if (!needs.has(node) || passes(way, node)) continue;
      const calls = callers.of(way, at);
      if (calls.length > 0) return calls.map((call) => ({ ...call, next: { way, owner: at } }));
    }
    return [];
  }

  /** Whether it is told by a function that the app has and never uses. */
  private isUnused(way: Way, { needs, questions }: Told): boolean {
    return (
      questions.length === 0 &&
      way.around.some((node, at) => needs.has(node) && this.callers.isUnused(way, at))
    );
  }

  private keep({ module, node, around }: Way, questions: Question[], partly: boolean): void {
    const known = this.asked.get(node);
    this.asked.set(node, {
      place: { module, node, around },
      questions: different([...(known?.questions ?? []), ...questions]),
      partly: partly || known?.partly === true
    });
  }
}

/** Whether the way already goes through a function. */
function passes(way: Way, node: Node): boolean {
  for (let at = way.next; at; at = at.way.next) if (at.way.around[at.owner] === node) return true;
  return false;
}

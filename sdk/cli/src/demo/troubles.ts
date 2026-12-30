/**
 * What went wrong behind a red box, on one line, for the person who has the app
 * open: which call it was, how it ended, and the platform's own reason for it,
 * also when the function caught that reason and told the page something nicer.
 *
 * What fails only because nothing leaves this machine is told apart: that is
 * not the app's fault.
 */

import type { Answer } from "../local-app/answers.js";
import type { DataCall } from "../local-app/calls.js";
import type { FunctionRun } from "../sample-data/own-functions.js";

/** One call a page made, and how it went. */
export interface Heard {
  call: DataCall;
  /** `undefined` when nothing here answers such a call. */
  answer: Answer | undefined;
  /** For a function that ran: what happened inside. */
  run?: FunctionRun;
}

/** Longer than this is somebody's data or a stack, not a reason. */
const MOST = 400;

const cut = (text: string, most: number): string =>
  text.length > most ? `${text.slice(0, most)}…` : text;

export const firstLine = (text: string): string => cut(text.trim().split("\n")[0] ?? "", MOST);

/** `a, b, c and 4 more`. */
export const listed = (names: string[]): string =>
  names.slice(0, 3).join(", ") + (names.length > 3 ? ` and ${names.length - 3} more` : "");

/** What the page asked, in a few words. */
function asked({ kind, name, method, path, body }: DataCall): string {
  if (kind === "function") return name;
  if (kind !== "semantic" && kind !== "sql") return `${method} ${path}`;
  const { measures, dimensions, sql } = (body ?? {}) as Record<string, string | string[]>;
  if (kind === "sql") return `the SQL \`${cut(String(sql).replace(/\s+/g, " ").trim(), 60)}\``;
  const names = [measures ?? [], dimensions ?? []].flat();
  return `the data model, asked for ${listed(names) || "nothing"},`;
}

/** `TypeError: x is not a function (functions/save.ts:12)`, out of the platform's text. */
function thrownIn(text: string): string {
  const place = /\n\s+at (\S+:\d+)/.exec(text)?.[1];
  const said = firstLine(text.replace(/^function threw: /, ""));
  return place ? `${said} (${place})` : said;
}

/** The reason in an answer that says no: `{ message }` or `{ error }`. */
function reasonIn(json: unknown): string {
  const { message, error } = (json ?? {}) as Record<string, unknown>;
  const reason = [message, error].find((said) => typeof said === "string" && said !== "");
  return typeof reason === "string" ? firstLine(reason) : "it did not say why";
}

/** Why it threw. A function may have its answer, and fail in what it did not wait for. */
const thrownBy = ({ answer, run }: Heard): string | undefined => answer?.thrown ?? run?.thrown;

const failed = (heard: Heard): boolean =>
  thrownBy(heard) !== undefined || (heard.answer?.status ?? 0) >= 400;

/**
 * What the platform refused a function that ran. A rule that a table holds, such as one row for a
 * day, is no refusal: a function may count on it. That a column has to be filled it rather forgot.
 */
const refusedIn = ({ run }: Heard): string[] =>
  run?.refused.filter((one) => run.status >= 500 || !/\[23(?!502)\w{3}\]/.test(one)) ?? [];

/** What a function was refused that answered well all the same. */
export function without(heard: Heard): string[] {
  const refused = failureOf(heard) ? [] : refusedIn(heard).slice(0, 1);
  return refused.map((one) => `${heard.call.name} went on without ${firstLine(one)}`);
}

/** The app's own function says no in its own words: not filled in, not on file. That is its work. */
export function saysNo(heard: Heard): boolean {
  const { answer, run } = heard;
  if (!run || !answer || !failed(heard) || thrownBy(heard) !== undefined) return false;
  // `503` is a function's own word, too: not now, try again later.
  const isBroken = answer.status >= 500 && answer.status !== 503;
  return !isBroken && refusedIn(heard).length === 0;
}

/** How a call failed; `undefined` when it did not. */
export function failureOf(heard: Heard): string | undefined {
  const { call, answer } = heard;
  if (!answer || !failed(heard)) return undefined;
  const thrown = thrownBy(heard);
  if (thrown !== undefined) return `${asked(call)} failed: ${thrownIn(thrown)}`;
  const reason = reasonIn(answer.json);
  const cause = firstLine(refusedIn(heard)[0] ?? "");
  const why = reason.includes(cause) ? reason : `${reason} ← ${cause}`;
  return `${asked(call)} answered ${answer.status}: ${why}`;
}

/** A mistake in the code of a function, and no word of its own or of the platform's. */
const SLIP = /^function threw: (?:Type|Reference|Range)Error: /;

/** What a call failed for want of: a host or an AI that nothing here asks, or a part of the platform. */
export function outsideFor(heard: Heard): string[] {
  const { call, answer, run } = heard;
  if (!answer) return [`the platform's ${call.name}`];
  const isIts = refusedIn(heard).length > 0 || SLIP.test(thrownBy(heard) ?? "");
  return failed(heard) && !isIts ? (run?.outside ?? []) : [];
}

/**
 * What only made-up rows are to blame for: a row that is there already or is not; columns asked for
 * by a pattern, which none fits that was made up; a word out of a column that nobody knows the
 * meaning of, such as 'Contract B'; and SQL for a database that is not on this machine.
 * All else that a database refuses, it would refuse the customer as well.
 */
const MADE_UP =
  /\[2350[35]\]|No matching columns found|["'“][A-Z][a-z ]* [ABC]\b|SQL cannot be run here/;

/** Why what went wrong in a call may be no fault of the app after all: a person can tell. */
export function excuse(heard: Heard): string | undefined {
  const { refused = [], outside = [], status = 0 } = heard.run ?? {};
  const reasons = refused.length > 0 ? refused : [failureOf(heard) ?? ""];
  const isAll = (kind: RegExp) => reasons.every((one) => kind.test(one));
  if (isAll(MADE_UP)) return "It may be the made-up rows that are in the way.";
  const isNo = status >= 400 && status < 500;
  if (isNo && isAll(/\[23\w{3}\]/)) return "It may be a no of its own.";
  const isWithout = outside.length > 0 && refused.length === 0;
  return isWithout ? `It may be so only without ${listed(outside)}.` : undefined;
}

/** Made-up rows are no excuse where the row that is in the way is the person's own. */
const isExcused = (heard: Heard): boolean => !!excuse(heard) && !heard.run?.wasSavedBefore;

/** Why a call got no answer. When it failed only for want of what is outside, `besides` says so. */
export const troubleIn = (heard: Heard): string | undefined =>
  outsideFor(heard).length > 0 ? undefined : failureOf(heard);

/** What the app is to blame for. Of the other calls that failed `besides` tells. */
export const faultIn = (heard: Heard): string | undefined =>
  saysNo(heard) || isExcused(heard) ? undefined : troubleIn(heard);

/**
 * What else a person wants to know of a call: its own no, that only made-up rows stood in its way,
 * what it did without, what it would have sent.
 */
export function besides(heard: Heard): string[] {
  const { call, answer, run } = heard;
  const who = asked(call);
  if (!answer) return [`${who}: nothing on this machine answers that`];
  const { outside = [], wouldHave = [] } = run ?? {};
  const no = troubleIn(heard);
  const lines: string[] = [];
  if (no && saysNo(heard)) lines.push(no);
  else if (no && isExcused(heard)) lines.push(`${no} (${excuse(heard)})`);
  if (outside.length > 0) lines.push(`${who} needs ${listed(outside)}, which it did not get`);
  lines.push(...without(heard));
  if (wouldHave.length > 0) lines.push(`${who} would have ${listed(wouldHave)}`);
  return lines;
}

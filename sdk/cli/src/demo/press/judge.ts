/**
 * What came of a press, and whose doing it is: a fault of the app, a "no" of one
 * of its functions, or something that is only so on this machine. And what only
 * a person can tell from a fault, for it may be meant.
 */

import { excuse, failureOf, type Heard, listed, outsideFor, saysNo, without } from "../troubles.js";
import type { Came } from "./hand.js";

/**
 * Something that came of an act: why it is no fault, as in `asks for a file` (a
 * fault has none); what it is, in whole words, as the platform says it; what is
 * the same for one thing, wherever it shows and whatever was typed; and whether
 * the app may mean it so.
 */
export type Note = { why?: string; what: string; key: string; isDoubt?: true };

/** What is called so has done something when it works. */
const TAKES_AWAY = /^(?:remove|delete|close|dismiss|discard)\b|^[×✕✖]$/i;

const BACK = "it goes back to what it was, and nothing says why";
const UNSEEN = "nothing comes of it that can be seen";
const NOT_DONE = "not done, as nothing leaves this machine";
const NOT_HERE = "needs what no demo has";
/** What a page may do that a demo cannot follow. */
const BESIDE = /^(?:asks for a file$|leads out of the app: )/;

/** It is known by who is to blame and the reason, without quoted words and all that holds a number. */
function noteOn(said: string, why?: string, about = ""): Note {
  // The time of day is another one in the next run.
  const what = said.replace(/T\d\d:\d\d:\d\d[\d.]*[Z…]?/g, "");
  const [who, ...reason] = what.split(": ");
  const words = reason.join(": ").replace(/\s*(?:"[^"]*"|“[^”]*”|\S*\d\S*)/g, "");
  return { why, what, key: [who || why, words, about].join(" ") };
}

/** The last box of a filter that stays on, a letter that a field for digits lets go, a row that is there already. */
const doubt = (note: Note): Note => ({ ...note, isDoubt: true });

/** Whose doing it is that a call failed. */
function failedCall(heard: Heard, isSaid: boolean): Note[] {
  // A mistake may hide behind a host that was not reached: the reason is told in any case.
  const what = failureOf(heard);
  const hosts = listed(outsideFor(heard));
  if (hosts) return [noteOn([what, hosts].filter(Boolean).join(" ← "), NOT_HERE)];
  if (what === undefined) return [];
  if (saysNo(heard)) {
    const no = noteOn(what, "its own function says no");
    // A page that says it already does not change at the next one: both are the same thing.
    return [isSaid ? no : doubt({ key: no.key, what: `${what} The page does not say so.` })];
  }
  const [note, why] = [noteOn(what), excuse(heard)];
  return [why ? doubt({ key: note.key, what: `${note.what} (${why})` }) : note];
}

/** A good answer out of the app's own tables: what it says will be there again. */
const isKept = ({ run }: Heard): boolean =>
  !!run && run.status < 300 && [...run.outside, ...run.wouldHave, ...run.refused].length === 0;

/** Whether a box or a field that lies free stands as it did, and the page says nothing. */
function isBack({ step, now, heard, isSaid }: Came): boolean {
  const { control, value } = step ?? {};
  if (!control || !now || now.off || now.turn >= 90 || isSaid) return false;
  const isPut = control.kind === "box" || (value ?? control.state) !== control.state;
  // What the data model is asked is made up, and knows nothing of the change.
  const asks = heard.filter(({ call }) => !/beacon|frame/.test(call.kind));
  return isPut && now.state === control.state && asks.every(isKept);
}

/** Whether nobody can tell a press from none. What waits for something was not pressed at all. */
const isDead = ({ step, now, isSeen }: Came): boolean =>
  !!step && !isSeen && !now?.off && !/field|box/.test(step.control.kind);

/** What came, as far as it is worth a word. */
export function judge(came: Came): Note[] {
  const { heard, broke, wrote, needs, looks, waits, said, isSaid, step } = came;
  const { name = "", like, says } = step?.control ?? {};
  const beside = said.filter((one) => BESIDE.test(one)).map((one) => one.split(": "));
  const notes = heard.flatMap((one) => failedCall(one, !step || isSaid));
  notes.push(...beside.map(([why, what = ""]) => noteOn(what, why, says)));
  // What a page does not catch after a call that failed is that call once more.
  if (notes.length === 0) notes.push(...broke.map((what) => noteOn(what)));
  notes.push(...needs.map((host) => noteOn(host, NOT_HERE)));
  // A function that answers well may hide from the page that nothing was saved.
  const told = [...waits, ...heard.flatMap((one) => (excuse(one) ? [] : without(one)))];
  for (const what of notes.length + told.length ? told : wrote) notes.push(doubt(noteOn(what)));
  // Hardly a page writes down an error for want of a font.
  notes.push(...looks.map((host) => noteOn(host, NOT_HERE)));
  if (isBack(came)) notes.push(doubt(noteOn(BACK, undefined, like)));
  if (notes.length === 0 && isDead(came)) {
    const isMissed = TAKES_AWAY.test(name);
    notes.push(isMissed ? doubt(noteOn(UNSEEN, undefined, like)) : noteOn("", UNSEEN, says));
  }
  // What a good call would have sent, or written where a demo keeps nothing.
  for (const { call, run } of heard)
    if (run?.wouldHave.length)
      notes.push(noteOn(`${call.name}: it would have ${listed(run.wouldHave)}`, NOT_DONE));
  return notes;
}

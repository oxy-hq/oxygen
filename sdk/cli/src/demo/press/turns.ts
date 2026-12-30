/** Which things have their turn to be pressed, and which are left out as they are like one that had it. */

import { kindOf } from "../screens.js";
import { type Found, told, type Way } from "./again.js";
import type { Control } from "./parts.js";

const ALIKE = "left out, as something made like it was pressed";

/** So often a screen has the same words pressed: `Save` on each card of the settings. */
const SAME_WORDS = 4;

/** What asks back may say the same as what it asks about: `Delete`, and `Delete` once more. */
const isAgain = ({ kind, says }: Control, { steps }: Way): boolean =>
  kind === "button" && steps.at(-1)?.control.says === says && steps.at(-2)?.control.says !== says;

/** What asks back comes first. */
export const turnOf = (one: Control, way: Way): number => (isAgain(one, way) ? -1 : one.turn);

/** Where it has its turn: at its screen, and under its heading on any other, by how it is made. */
function placesOf(control: Control, way: Way): [here: string, under: string] {
  const screen = kindOf(way.screen);
  const made = `${isAgain(control, way)} ${control.like}`;
  return [`${screen} ${made}`, `under ${control.under || screen} ${made}`];
}

export class Turns {
  /** How many had theirs, by their places, and by those with what is written on them. */
  readonly #had = new Map<string, number>();
  /** What had its turn, on whatever screen, and what did not as something like it had. */
  readonly #keys = new Set<string>();
  readonly #alike = new Map<string, Found>();

  /** What was not pressed, as something made like it was. */
  get alike(): Found[] {
    return [...this.#alike].filter(([key]) => !this.#keys.has(key)).map(([, found]) => found);
  }

  #count(at: string): number {
    return this.#had.get(at) ?? 0;
  }

  /** Whether a press on `control` may say something new: nothing like it had a turn. It has its own then. */
  take(control: Control, way: Way): boolean {
    const { kind, says, off, key } = control;
    const name = `${kindOf(way.screen)} ${kind} ${says}`;
    // What a desk has too is left out on a phone.
    if (way.isPhone && this.#had.has(name)) return false;
    if (!way.isPhone) this.#had.set(name, 1);
    if (off && this.#had.has(`off ${way.screen} ${key}`)) return false;
    const isNew = this.#isNew(control, placesOf(control, way));
    if (isNew) this.#keys.add(key);
    // A link leads to a screen that has its own turn.
    else if (kind !== "link" && !this.#alike.has(key))
      this.#alike.set(key, { ...told({ ...way, steps: [...way.steps, { control }] }), why: ALIKE });
    return isNew;
  }

  #isNew({ says, worth }: Control, [here, under]: [string, string]): boolean {
    if (Math.max(this.#count(here), this.#count(under)) >= worth) return false;
    if (this.#count(under + says) > 0) return false;
    if (this.#count(here + says) >= Math.min(worth, SAME_WORDS)) return false;
    for (const at of [here, under, here + says, under + says])
      this.#had.set(at, this.#count(at) + 1);
    return true;
  }

  /** What was off has had no turn: it has one once it is on, and so has one like it. */
  giveBack(control: Control, way: Way): void {
    this.#had.set(`off ${way.screen} ${control.key}`, 1);
    for (const at of placesOf(control, way))
      for (const one of [at, at + control.says]) this.#had.set(one, this.#count(one) - 1);
  }
}

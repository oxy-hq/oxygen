/**
 * Everything on every screen of an app, pressed once.
 *
 * What a press opens is pressed too, a few presses deep. Nothing is put back
 * after a press: what comes next is reached as a person would, and by opening
 * the screen anew when that fails. So what is seen here is a hint, no more:
 * `again.ts` looks for each once more.
 */

import * as log from "../../ui/log.js";
import { Screens, screenAt } from "../screens.js";
import { type Found, type Seen, told, type Way, waysTo } from "./again.js";
import type { Came, Hand } from "./hand.js";
import { judge } from "./judge.js";
import type { Control } from "./parts.js";
import { Turns, turnOf } from "./turns.js";

/** An entry of a menu, in a dialog, behind a tab, in the third step of a form. */
const DEEPEST = 6;

/** Why something was left out. */
const LATE = "left out, as no time was left";
const DEEP = `left out, as it lies more than ${DEEPEST} presses deep`;
const OFF = "left out, as it could not be pressed when its turn came";
export const GAVE_UP = "left out, as the browser gave up";

/** Behind so many presses that nothing more is opened there. */
const isDeep = ({ steps }: Way): boolean =>
  steps.filter(({ value }) => value === undefined).length >= DEEPEST;

/** The last of `steps` as it is on the page now, once those before it are pressed where it takes that. */
async function follow(hand: Hand, steps: Control[]): Promise<Control | undefined> {
  const here = await hand.find(steps.at(-1));
  const before = here || steps.length === 1 ? undefined : await follow(hand, steps.slice(0, -1));
  if (before && !before.chosen) await hand.use(before);
  return before ? hand.find(steps.at(-1)) : here;
}

export class Walk {
  readonly screens: Screens;
  readonly #turns = new Turns();
  /** Five minutes for all of it. To look at one thing once more takes some of that. */
  readonly #until = Date.now() + 300_000;
  /** What came of a press, by what tells it from the rest. */
  readonly seen = new Map<string, Seen>();
  readonly left: Found[] = [];
  presses = 0;
  /** Where the last press led to, when that is a screen that something links to. */
  #led?: string;

  constructor(readonly hand: Hand) {
    this.screens = new Screens(hand.demo.app);
  }

  get alike(): Found[] {
    return this.#turns.alike;
  }

  /** Press everything on every screen, at desk width and then what only a phone has. */
  async all(): Promise<this> {
    for (let path = this.screens.next(); path !== undefined; path = this.screens.next()) {
      log.info(`  /${path}`);
      await this.#screen({ screen: path, isPhone: false, steps: [] });
    }
    for (const screen of this.screens.paths)
      await this.#screen({ screen, isPhone: true, steps: [] });
    if (!this.hand.browser.isConnected()) throw new Error("the browser ended before the work did");
    return this;
  }

  /** Where the page is now: a screen, or the whole address of what is not in the app. */
  #at = (): string => screenAt(this.hand.page.url(), this.hand.root) ?? this.hand.page.url();
  #isLate = () => Date.now() > this.#until - 4_000 * Math.min(this.seen.size, 30);

  /** Press all on one screen. What nobody foresaw ends that, and not the whole run. */
  async #screen(way: Way): Promise<void> {
    const leave = (why: string) => void this.left.push({ ...told(way), way: [], why });
    if (this.#isLate()) return leave(LATE);
    const work = this.hand.open(way.screen, way.isPhone).then((came) => {
      this.#take(way, came);
      // The address of the app itself often leads on to its first screen.
      way.screen = this.#at();
      return this.#explore(way, came.there);
    });
    await work.catch(({ message }) => leave(`${GAVE_UP}: ${message}`));
  }

  /** Press what `way` has led to, one after another. */
  async #explore(way: Way, there: Control[]): Promise<void> {
    const links = there.flatMap(({ href }) => href ?? []);
    this.screens.add(links, this.hand.root);
    // What lies under the dialog of another screen has its turn there.
    const isHere = ({ turn }: Control) => turn < 90 || this.#at() === way.screen;
    const todo = there.filter((one) => isHere(one) && this.#turns.take(one, way));
    for (const next of todo.sort((a, b) => turnOf(a, way) - turnOf(b, way))) {
      const why = this.#isLate() ? LATE : isDeep(way) ? DEEP : OFF;
      const here = why === OFF && (await this.#reach(next, way));
      if (here && (here.chosen || (await this.#press(here, way)))) continue;
      if (next.off) this.#turns.giveBack(next, way);
      this.left.push({ ...told({ ...way, steps: [...way.steps, { control: next }] }), why });
    }
  }

  /**
   * Press one thing, once what it sends off is filled in, and then what that
   * opens. It is not pressed when it waits for something else.
   */
  async #press(control: Control, way: Way): Promise<boolean> {
    const fields = (await this.hand.ask("fieldsOf", control.id)) ?? [];
    const empty = fields.filter(({ state }) => state === "");
    const on = { ...way, steps: [...way.steps] };
    way.at = this.#at();
    let did!: Came;
    // A form that is filled already is sent off with something changed.
    for (const one of [...(empty.length ? empty : fields.slice(0, 1)), control]) {
      did = await this.hand.use((await this.hand.find(one)) ?? one);
      on.steps.push(...this.hand.done.slice(-1));
      this.#take(on, did);
    }
    if (!did.isSeen && did.now?.off) return false;
    this.presses += 1;
    const now = this.#at();
    this.#led = now !== way.at && this.screens.knows(now) ? now : undefined;
    if (this.#isElsewhere(way)) this.screens.add([this.hand.page.url()], this.hand.root);
    else await this.#explore(on, did.there);
    return true;
  }

  /** Whether the page has gone to another screen, which has its own turn, or answers no more. */
  #isElsewhere({ screen, at }: Way): boolean {
    const now = this.#at();
    if (this.hand.isStuck || now.split("?")[0] !== screen.split("?")[0]) return true;
    return now !== screen && now !== at && now === this.#led;
  }

  /**
   * `next` after `way`: on this page, or on the one before it when the address has changed; and on
   * one that is opened anew when it is gone from there, or off by now.
   */
  async #reach(next: Control, way: Way, isBack = false): Promise<Control | undefined> {
    const steps = [...way.steps.map(({ control }) => control), next];
    const here = this.#isElsewhere(way) ? undefined : await follow(this.hand, steps);
    if (here && (next.off || !here.off)) return here;
    if (!isBack && !this.hand.isStuck && this.#at() !== way.screen)
      return this.hand.back().then(() => this.#reach(next, way, true));
    this.#take({ ...way, steps: [] }, await this.hand.open(way.screen, way.isPhone));
    return follow(this.hand, steps);
  }

  /** Take in what came at the end of `way`, to look for it again later. */
  #take(way: Way, came: Came): void {
    for (const note of judge(came).filter(({ key }) => !this.seen.has(key)))
      this.seen.set(note.key, { ...note, ways: waysTo(way, this.hand.done, note) });
  }
}

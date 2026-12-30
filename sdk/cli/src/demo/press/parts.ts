/** What `page/press.ts` tells of a page: the things on it that a hand can press or fill. */

export interface Control {
  /** Its number, for as long as the page stays. */
  id: number;
  /** Finds it again once the page was loaded anew. */
  key: string;
  /** A box is on or off or one of a few; a field holds what is typed or chosen. */
  kind: "button" | "box" | "field" | "link" | "tab";
  /** What is written on it, or what a screen reader calls it: `Save (in the row “Milk”)`. */
  name: string;
  /** The same for things made the same way under the same tab: the pencil in each of 40 rows. */
  like: string;
  /** Its words without those of its row and without numbers: tells `Edit` from `Copy`. */
  says: string;
  /** The heading it stands under, if any. What an app shows around every screen has one of its own. */
  under: string;
  /** Of things made like this one, so many that say something else are worth a press. */
  worth: number;
  /** On or off, or what is in it. */
  state: string;
  /** Cannot be pressed now. */
  off: boolean;
  /** Is what is chosen already, or where the page is: one more press does nothing. */
  chosen: boolean;
  /**
   * What is filled in or chosen comes first, 0, then what sends that off, and
   * what takes away last; from 90 what lies under a dialog that is in the way.
   */
  turn: number;
  /** Where a link leads. */
  href?: string;
}

export interface PressPage {
  list(): Control[];
  /** All words on the page, but for the time of day. */
  words(): string;
  /** Where to press it, once it is in the window; `null` when something lies over it. */
  placeOf(id: number): Promise<[x: number, y: number] | null>;
  /** The thing itself, for the browser's own ways to fill a field. */
  element(id: number): unknown;
  /** Something a person might put in a field, other than what is in it. */
  valueFor(id: number): string;
  /** The fields that a button sends off. */
  fieldsOf(id: number): Control[];
  /** How often anything happened that a person may notice, since the page was opened. */
  happened(): Promise<number>;
}

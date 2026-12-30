/**
 * What goes between the command and the pages it opens: an app's own, and the
 * report. Types only, as a page has none of what the command runs on.
 */

import type { Spot } from "./spot.js";

export type Both<T> = readonly [before: T, after: T];

/** One of some switches of which exactly one is on. */
export interface Switch {
  label: string;
  on: boolean;
  id: number;
  /** The heading of the card it is in; empty or absent when nothing around it has one. */
  card?: string;
}

/** What a press unfolds where it stands. */
export interface Folds {
  /** Those to press. */
  ids: number[];
  /** At how many places there is more, with those in the rows of lists, the rows themselves, the app's own menus, and next pages. */
  all: number;
}

export interface Link {
  /** From the root of the host, with its query, and its `#/…` when that names a screen. */
  path: string;
  label: string;
  /** In what the page uses to get about, and not in what it is about. */
  nav: boolean;
}

/** What `page/compare.ts` puts on the page of an app. */
export interface PageParts {
  /** Done when the page has drawn all it put off. */
  idle(): Promise<void>;
  read(): Spot[];
  switches(): Switch[][];
  folds(): Folds;
  /** The control with this number in what was asked for last, unless something lies over it. */
  control(id: number): unknown;
  /** How many menus, hints and sheets lie over the page. */
  layers(): number;
  links(): Link[];
  height(): number;
  /** Stop all that moves by itself. */
  still(): void;
}

export interface Picture {
  /** A `data:` address. */
  url: string;
  width: number;
  height: number;
}

/** In CSS pixels of the picture. `null` where a version does not have it. */
export type Box = readonly [left: number, top: number, width: number, height: number] | null;

/** One place of something that differs. */
export interface Entry {
  /** The row or the card it is in. */
  where: string;
  /** What it was and what it is: `71,760 → 62,484`. Empty for a row that is new or gone. */
  move: string;
  /** Which of the views has it on its pictures. */
  view: number;
  boxes: Both<Box>;
}

/** One thing to say, with every place where it is seen. */
export interface Line {
  title: string;
  detail: string;
  entries: Entry[];
}

export interface ReportView {
  label: string;
  /** `null` for a version that does not have the screen. */
  pictures: Both<Picture | null>;
  /** All that differs in this view. */
  marks: Array<Both<Box>>;
}

export interface ReportScreen {
  label: string;
  /** What a tab says besides its name. */
  detail: string;
  views: ReportView[];
  lines: Line[];
  trouble: string[];
}

/** What the page of the report is given. */
export interface ReportData {
  app: string;
  /** What each version is called. */
  versions: Both<string>;
  /** What a reader has to know before all else. */
  above: string[];
  screens: ReportScreen[];
  /** The screens where nothing differs, by what can be said of them, each with how many numbers it has. */
  same: Array<[says: string, screens: string[]]>;
  notes: string[];
}

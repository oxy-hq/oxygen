/** What the picture of a check is drawn from. The page that draws it runs in a browser. */

/** Asked for and refused; worked out another way; or there in this branch only. */
export type State = "fails" | "moved" | "new";

/** The states, the one that hurts most first. */
export const STATES: readonly State[] = ["fails", "moved", "new"];

/** Something written another way in the data model or in the SQL behind it. */
export interface Cause {
  id: string;
  path: string;
  line: number;
  /** The most telling differences: where, and the words before and after. */
  pieces: { where: string; was?: string; now?: string }[];
}

/** Fields that changed for the same reason and that the same screens read. */
export interface FieldRow {
  id: string;
  names: string[];
  state: State;
  /** What is wrong, in a few words. */
  note?: string;
  causes: string[];
  /** The screens that read one of them. */
  readers: string[];
}

export interface PictureView {
  name: string;
  rows: FieldRow[];
}

export interface PictureScreen {
  id: string;
  name: string;
  /** Where it asks: `src/Page.tsx:12`. */
  places: string[];
}

export interface PictureApp {
  id: string;
  name: string;
  /** This branch does not change it. */
  untouched: boolean;
  screens: PictureScreen[];
}

export interface PictureData {
  title: string;
  facts: string;
  causes: Cause[];
  views: PictureView[];
  apps: PictureApp[];
}

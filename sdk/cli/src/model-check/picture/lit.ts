/** What belongs together in the picture: one thing is pressed, and its whole path lights up. */

import type { PictureData } from "./shape.js";

export interface Picked {
  kind: "cause" | "row" | "screen" | "app";
  id: string;
}

/** By id: causes, rows of fields, and screens. */
export type Lit = ReadonlySet<string>;

export function litBy({ views, apps }: PictureData, { kind, id }: Picked): Lit {
  const ofApp = apps.find((app) => app.id === id)?.screens.map((screen) => screen.id);
  // Of a screen or an app its own readers only; of the rest, all of them.
  const own = kind === "screen" ? [id] : ofApp;
  const rows = views
    .flatMap((view) => view.rows)
    .filter((row) => {
      if (own) return row.readers.some((reader) => own.includes(reader));
      return kind === "cause" ? row.causes.includes(id) : row.id === id;
    });
  return new Set([
    ...(kind === "cause" ? [id] : rows.flatMap((row) => row.causes)),
    ...rows.map((row) => row.id),
    ...(own ?? rows.flatMap((row) => row.readers))
  ]);
}

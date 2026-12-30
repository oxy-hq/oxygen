/** From a check to its picture: what changed, the fields it moves, and the screens that read them. */

import { posix } from "node:path";
import type { Changed } from "../check/changes.js";
import type { ModelCheck, RefusedFor } from "../check/check-model.js";
import type { AppName, Failing, Where } from "../check/failures.js";
import { fieldOf, onlyOnce, partsOf, together, viewOf } from "../check/words.js";
import type { Cause, FieldRow, PictureApp, PictureData, State } from "./shape.js";
import { factsOf, titleOf } from "./title.js";

const MOST_PIECES = 2;

interface Field {
  view: string;
  name: string;
  state: State;
  note?: string;
  causes: Set<string>;
  readers: Set<string>;
}

/** What of a fault is drawn; a whole data model can be at fault as well. */
type Shown = Pick<Failing, "asked" | "meant" | "why" | "at"> & {
  about: Failing["about"] | RefusedFor["about"];
};

/** Where something stands on average among those it is joined with. */
const middleOf = (places: readonly number[]): number =>
  places.reduce((sum, place) => sum + place, 0) / Math.max(places.length, 1);

/** Puts together who reads what, one field and one place at a time. */
class Drawing {
  private readonly causes: Cause[] = [];
  private readonly fields = new Map<string, Field>();
  private readonly apps = new Map<string, PictureApp>();

  constructor(private readonly check: ModelCheck) {}

  addFailing({ asked, meant, why, at, about }: Shown, state: State): void {
    const note = [why.replaceAll("`", ""), meant && `did you mean ${meant}?`];
    for (const name of asked) {
      const isField = about === "field";
      const view = isField ? viewOf(name) || "no view named" : name;
      const field = this.fieldAt(view, isField ? fieldOf(name) : `the whole ${about}`, state);
      if (state === "fails") field.note = note.filter(Boolean).join(", ");
      for (const where of at) this.addReader(field, where);
    }
  }

  addChanged({ why, fields, at }: Changed): void {
    const [first] = why;
    const id = `cause ${this.causes.length + 1}`;
    if (first) {
      const pieces = why.slice(0, MOST_PIECES).map(({ where, was, now }) => ({ where, was, now }));
      this.causes.push({ id, path: first.path, line: first.line, pieces });
    }
    for (const name of fields) {
      const field = this.fieldAt(viewOf(name), fieldOf(name), "moved");
      if (first) field.causes.add(id);
      for (const where of at) if (where.fields.includes(name)) this.addReader(field, where);
    }
  }

  private fieldAt(view: string, name: string, state: State): Field {
    const key = `${state} ${view}.${name}`;
    const nobody = { causes: new Set<string>(), readers: new Set<string>() };
    const field = this.fields.get(key) ?? { view, name, state, ...nobody };
    this.fields.set(key, field);
    return field;
  }

  private appOf({ dir, name }: AppName): PictureApp {
    const untouched = this.check.apps.find((app) => app.dir === dir)?.untouched ?? false;
    const app = this.apps.get(dir) ?? { id: dir, name, untouched, screens: [] };
    this.apps.set(dir, app);
    return app;
  }

  private addReader(field: Field, where: Where): void {
    const app = this.appOf(where.app);
    const place = `${posix.relative(app.id, where.path)}:${where.line}`;
    for (const name of partsOf(where)) {
      const id = `${app.id} ${name}`;
      const known = app.screens.find((screen) => screen.id === id);
      const screen = known ?? { id, name, places: [] };
      if (!known) app.screens.push(screen);
      screen.places = onlyOnce([...screen.places, place]);
      field.readers.add(id);
    }
  }

  /** What will fail stands first, then the apps that this branch does not touch. */
  private sortedApps(): PictureApp[] {
    const fields = [...this.fields.values()].filter(({ state }) => state === "fails");
    const failing = new Set(fields.flatMap(({ readers }) => [...readers]));
    const weight = ({ screens, untouched }: PictureApp): number =>
      (screens.some(({ id }) => failing.has(id)) ? 2 : 0) + (untouched ? 1 : 0);
    return [...this.apps.values()].sort((a, b) => weight(b) - weight(a));
  }

  /** Fields that nothing in the picture tells apart are one row of it. */
  private rowsOf(fields: readonly Field[]): FieldRow[] {
    const alike = together(fields, ({ state, note, causes, readers }) =>
      JSON.stringify([state, note, [...causes], [...readers].sort()])
    );
    return [...alike.values()].flatMap(([field, ...others], index) => {
      if (!field) return [];
      const { view, name, state, note, causes, readers } = field;
      const names = [name, ...others.map((other) => other.name)];
      const id = `${view} ${index + 1}`;
      return [{ id, names, state, note, causes: [...causes], readers: [...readers].sort() }];
    });
  }

  /** Fields in the order of the screens that read them, so that few lines cross. */
  data(): Pick<PictureData, "causes" | "views" | "apps"> {
    const apps = this.sortedApps();
    const screens = apps.flatMap((app) => app.screens.map(({ id }) => id));
    const placeOf = ({ readers }: FieldRow): number =>
      middleOf(readers.map((id) => screens.indexOf(id)));
    const views = [...together(this.fields.values(), ({ view }) => view)]
      .map(([name, fields]) => ({
        name,
        rows: this.rowsOf(fields).sort((a, b) => placeOf(a) - placeOf(b))
      }))
      .sort((a, b) => middleOf(a.rows.map(placeOf)) - middleOf(b.rows.map(placeOf)));
    return { causes: this.causes, views, apps };
  }
}

export function pictureOf(check: ModelCheck): PictureData {
  const drawing = new Drawing(check);
  for (const { name, already, ...broken } of check.broken) {
    if (!already) drawing.addFailing({ ...broken, asked: [name || "data model"] }, "fails");
  }
  for (const fault of check.willFail) if (!fault.already) drawing.addFailing(fault, "fails");
  for (const fault of [...check.unfilled, ...check.stillAsked]) drawing.addFailing(fault, "fails");
  for (const change of check.changed) drawing.addChanged(change);
  for (const fault of check.waiting) drawing.addFailing(fault, "new");
  return { title: titleOf(check), facts: factsOf(check), ...drawing.data() };
}

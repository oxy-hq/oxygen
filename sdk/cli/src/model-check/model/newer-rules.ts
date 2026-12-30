/**
 * What the platform refuses a data model for as a whole, and the engine on npm
 * does not, for it is older: a rollup, or a group of peers, that names a field
 * which is not there. A field that is taken away can take all of the model
 * with it.
 */

import type { DataModel, Field, View, Written } from "./data-model.js";
import type { Step } from "./lines.js";

/** Something in a file that the platform does not take. */
export interface Slip {
  why: string;
  /** Where in the file it stands. */
  at: Step[];
}

const list = (value: unknown): string[] => (value ? [value].flat().map(String) : []);

const quoted = (names: readonly string[]): string => names.map((name) => `\`${name}\``).join(", ");

/** The platform puts a count of rows into every view. */
const has = ({ measures, dimensions }: View, kind: Field["kind"], name: string): boolean =>
  kind === "dimension" ? dimensions.has(name) : measures.has(name) || name === "__oxy_row_count";

/** A rollup is worked out from its own view alone. */
function inRollups(view: View): Slip[] {
  return view.rollups.flatMap(({ name: named, measures, dimensions, time_dimension }) => {
    const [name = ""] = list(named);
    const lacks = (kind: Field["kind"], names: string[]): Slip[] => {
      const gone = names.filter((each) => !has(view, kind, each.replace(`${view.name}.`, "")));
      const why = `its rollup \`${name}\` lists ${quoted(gone)}, and it has no such ${kind}`;
      return gone.length > 0 ? [{ why, at: ["pre_aggregations", { named: name }] }] : [];
    };
    return [
      ...lacks("measure", list(measures)),
      ...lacks("dimension", [...list(dimensions), ...list(time_dimension)])
    ];
  });
}

const WORDS = {
  group: new Set(["band", "require", "min_peers", "exclude_self"]),
  band: new Set(["measure", "per", "tolerance", "window"])
};

/** A view, and those whose rows belong to its own, as sales do to a store: their numbers can be asked of it, too. */
function withParts(view: View, all: readonly View[], found = new Set([view])): Set<View> {
  const own = view.entities.filter(({ primary }) => primary);
  for (const each of all) {
    if (found.has(each) || !own.some(({ name }) => each.joinsBy.has(name))) continue;
    found.add(each);
    withParts(each, all, found);
  }
  return found;
}

/** How the peers of a thing are picked: by the size of a number, and by what has to be the same. */
function inGroups(view: View, { views }: DataModel): Slip[] {
  const isThere = (kind: Field["kind"], field: string): boolean => {
    const [owner = "", name = ""] = field.split(".");
    const own = views.get(owner);
    if (!own || kind === "dimension") return own !== undefined && has(own, kind, name);
    return [...withParts(own, [...views.values()])].some((each) => has(each, kind, name));
  };
  return view.entities.flatMap((entity) =>
    Object.entries(entity.groups).flatMap(([group, written]) => {
      const own = Object(written) as Written;
      const band = Object(own.band ?? {}) as Written;
      const unknown = [
        ...Object.keys(own).filter((key) => !WORDS.group.has(key)),
        ...Object.keys(band).filter((key) => !WORDS.band.has(key))
      ];
      const gone = [
        ...[band.measure, band.per].flatMap(list).filter((each) => !isThere("measure", each)),
        ...list(own.require).filter((each) => !isThere("dimension", each))
      ];
      const at: Step[] = ["entities", { named: entity.name }, "cohorts", group];
      const slip = (wrong: string[], why: string): Slip[] =>
        wrong.length > 0 ? [{ why: `the group of peers \`${group}\` ${why}`, at }] : [];
      return [
        ...slip(unknown, `says ${quoted(unknown)}, which is no word for one`),
        ...slip(gone, `is picked by ${quoted(gone)}, and there is no such field`)
      ];
    })
  );
}

const DIRECTIONS = new Set(["higher_is_better", "lower_is_better"]);

/** What a number says of itself: which group it is compared in, and which way is good. */
function inMeasures({ measures }: View, groups: ReadonlySet<string>): Slip[] {
  return [...measures.values()].flatMap(({ name, written }) => {
    const [[group], [direction]] = [list(written.default_cohort), list(written.direction)];
    const at = (key: string): Step[] => ["measures", { named: name }, key];
    const noGroup = `\`${name}\` is compared in \`${group}\`, and there is no such group`;
    const noWay = `\`direction\` of \`${name}\` has to be ${[...DIRECTIONS].join(" or ")}`;
    return [
      ...(group && !groups.has(group) ? [{ why: noGroup, at: at("default_cohort") }] : []),
      ...(direction && !DIRECTIONS.has(direction) ? [{ why: noWay, at: at("direction") }] : [])
    ];
  });
}

/** By view, all that only the platform's own engine finds wrong in it. */
export function slipsIn(model: DataModel): { view: View; slip: Slip }[] {
  const views = [...model.views.values()];
  const groups = new Set(
    views.flatMap(({ entities }) =>
      entities
        .filter(({ primary }) => primary)
        .flatMap(({ name, groups: own }) => Object.keys(own).map((group) => `${name}.${group}`))
    )
  );
  return views.flatMap((view) =>
    [...inRollups(view), ...inGroups(view, model), ...inMeasures(view, groups)].map((slip) => ({
      view,
      slip
    }))
  );
}

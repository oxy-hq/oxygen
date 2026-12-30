/**
 * What the fields of a data model are made of: their formula, their filters,
 * and the SQL behind them, down to the tables that nobody here fills.
 */

import type { SourceFiles } from "../run/resolve.js";
import { Made, pieceAt, type SqlText, under } from "../sql/made.js";
import { readQuery } from "../sql/query.js";
import { changing, Selected, Together, tableOf } from "../sql/select.js";
import { addedTo, PLAIN, type Place, type Table } from "../sql/sources.js";
import { type SqlToken, sqlTokens } from "../sql/tokens.js";
import { type Builds, buildsIn, namesIn, tableKey, toRun } from "./builds.js";
import type { DataModel, Field, View } from "./data-model.js";
import { linesIn } from "./lines.js";

/** Its name, words for people, and what only says how to look at the number: they never move it. */
const NO_PART =
  /^(?:name|description|label|samples|synonyms|meta|drivers|format|direction|default_cohort|segmentable|analysis)$/;

interface Part {
  /** What the file calls it: `expr`, `filters`, `type` … */
  key: string;
  written: string;
}

/** What is said of a field, part by part. */
function partsOf({ written, kind, name }: Field): Part[] {
  const { expr = kind === "dimension" ? name : "", filters, ...rest } = written;
  const part = (key: string, value: unknown): Part => ({
    key,
    written: typeof value === "string" ? value : JSON.stringify(value ?? "")
  });
  return [
    part("expr", expr),
    ...(Array.isArray(filters) ? filters : []).map((each) => part("filters", each?.expr)),
    ...Object.entries(rest).flatMap(([key, value]) => (NO_PART.test(key) ? [] : [part(key, value)]))
  ];
}

export class Definitions {
  /** The SQL files that fill tables. */
  readonly sqlFiles: ReadonlySet<string>;
  /** Where things stand in the YAML files of the model. */
  readonly linesOf: ReturnType<typeof linesIn>;
  readonly builds: Builds;
  private readonly tables = new Map<string, Table>();
  private readonly views = new Map<View, Table>();
  private readonly fields = new Map<Field, Made>();

  constructor(
    readonly model: DataModel,
    private readonly files: SourceFiles,
    /** The SQL files that may fill a table of this model. */
    sqlFiles: readonly string[]
  ) {
    this.builds = buildsIn(files, sqlFiles);
    this.sqlFiles = new Set([...this.builds.values()].flat().map(({ path }) => path));
    this.linesOf = linesIn(files);
  }

  /** What a field is made of; nothing when the model has none of that name. */
  private of(view: string, name: string, kind: Field["kind"]): Made[] {
    const own = this.model.views.get(view);
    const field = own?.[kind === "measure" ? "measures" : "dimensions"].get(name);
    if (!own || !field) return [];
    const known = this.fields.get(field) ?? new Made(() => this.partsOf(own, field));
    this.fields.set(field, known);
    return [known];
  }

  /** Every field that is called `view.field`: a dimension and a measure can share a name. */
  named(name: string): Made[] {
    const [view = "", field = ""] = name.split(".");
    return [...this.of(view, field, "measure"), ...this.of(view, field, "dimension")];
  }

  private partsOf(view: View, field: Field): Made[] {
    const { name, path } = view;
    const alias = name.toLowerCase();
    const own = { alias, join: "", table: alias, tokens: [], more: [] };
    return partsOf(field).flatMap(({ key, written }) => {
      const about = key === "expr" ? field.name : `${field.name}, ${key}`;
      const tokens = sqlTokens(written);
      const lineAt = (): number =>
        this.linesOf(path).at(`${field.kind}s`, { named: field.name }, key);
      const place = this.placeOf(name, { path, written, lineAt });
      if (key !== "expr" && key !== "filters") {
        const look = () => tokens.flatMap((token) => this.pointedAt(name, token));
        return [new Made(look, () => pieceAt(place, about, tokens, written))];
      }
      const select = { columns: [{ name: about, tokens }], sources: [own], rows: [] };
      return new Selected(select, { ...place, tableOf: () => this.viewOf(view) }).column(about);
    });
  }

  /** The rows of a view and their columns: those of its SQL, or of the table it names. */
  viewOf(view: View): Table {
    const { name, path, sql, table = name } = view;
    const written = sql ?? `from ${table}`;
    const lineAt = (at: number): number =>
      sql ? this.linesOf(path).inText(at, "sql") : this.linesOf(path).at("table");
    const place = this.placeOf(name, { path, written, lineAt });
    const known = this.views.get(view) ?? tableOf(readQuery(sqlTokens(written)), place);
    this.views.set(view, known);
    return known;
  }

  /** What a name in a FROM stands for. */
  readonly tableOf = (name: string): Table => {
    const key = tableKey(name);
    const known = this.tables.get(key);
    if (known) return known;
    // A table that is filled from itself, by any way round, is just itself there.
    this.tables.set(key, PLAIN);
    const queries = (this.builds.get(key) ?? []).map(({ path, query, into, isChange, isWhole }) => {
      const written = this.files.read(path) ?? "";
      const lineAt = (at: number): number => written.slice(0, at).split("\n").length;
      const place = this.placeOf(key, { path, written, lineAt });
      if (!isChange) {
        const own = tableOf(readQuery(query, into), place);
        return isWhole ? own : addedTo(own);
      }
      const names = namesIn(query).filter((name) => name !== key);
      return changing(query, names, place);
    });
    const [only = PLAIN, ...more] = queries;
    const table = more.length > 0 ? new Together(queries) : only;
    this.tables.set(key, table);
    return table;
  };

  /** The SQL files that must run before some fields show what is written anew in some of them. */
  readonly toRunFor = (names: readonly string[], isAnew: (path: string) => boolean): string[] => {
    const made = under(names.flatMap((name) => this.named(name)));
    const behind = new Set([...made].map(({ piece }) => piece?.text.path ?? ""));
    return toRun(this.builds, isAnew, (path) => behind.has(path));
  };

  private placeOf(slot: string, text: SqlText): Place {
    return { slot, text, tableOf: this.tableOf, pointedAt: (token) => this.pointedAt(slot, token) };
  }

  /** What `{{field}}` or `{{view.field}}` means in a text of `view`. */
  private pointedAt(view: string, { kind, text }: SqlToken): Made[] {
    if (kind !== "template") return [];
    const [first = "", second] = text.replace(/[{}\s]/g, "").split(".");
    const owners = second === undefined ? [view] : this.ownersOf(first);
    return owners.flatMap((owner) => this.named(`${owner}.${second ?? first}`));
  }

  /** The view of that name, or the views that an entity of that name is the key of. */
  private ownersOf(name: string): string[] {
    if (this.model.views.has(name)) return [name];
    return [...this.model.views.values()]
      .filter(({ entities }) => entities.some((each) => each.primary && each.name === name))
      .map((view) => view.name);
  }
}

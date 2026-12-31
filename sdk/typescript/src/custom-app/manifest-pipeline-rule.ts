// `pipelines` and `pipelineSource`: the refusals of the platform's publish
// check the schema cannot say, in its words and with its codes, so
// `oxyc validate` says what publish would.
//
// Two Rust modules are mirrored here:
//
// - `agentic_core::pipeline_manifest` (`check_pipelines`): the block on its
//   own — at most 8 pipelines, the name rules, no `builtin:` source, no
//   `sourceConfig` beside a function source, `destination` / `concurrency`
//   only as v1 runs them, limits between 1 and the ceiling, at least one
//   resource, the keys a disposition needs, no `replacing`, column types the
//   page loader knows.
// - `oxy_custom_apps::bundles::pipelines` (`check`): the block against the
//   app's functions — a source is a declared function that says
//   `"pipelineSource": true`, a source has no other trigger and no
//   `route: true`, and no function watches an `_aw_*` table or a `replace`
//   resource's table.
//
// Not mirrored: `check_migration_overlap`, which refuses an
// `airhouseMigrations` statement touching a pipeline's tables. It reads the
// migration files, which the manifest alone does not carry; publish says it.
//
// The schema (generated from the types below) says each value's shape, and
// `manifest-validate.ts` treats an unknown key under `pipelines` as an error,
// as publish does. Where the schema and this speak about one path, this
// sentence is kept (the catalogue rule in `validateOxyAppManifest`).
//
// Publish stops at the first problem; this reports every one.
//
// No imports: shared by the loader, `oxyc` and the Vite plugin. The block's
// types live here, the two fields too (`OxyAppManifest` and
// `OxyAppFunctionManifest` extend them): the schema generator follows the
// import.

/**
 * How a resource's rows are written: Airway's dispositions.
 *
 * - `append`: every row is added.
 * - `replace`: each run loads a new table and swaps it in at its end.
 * - `merge`: rows are upserted on `primaryKey` (needs it).
 * - `replace_by_parent`: a child's rows are replaced per parent, deleted by `mergeKey` (or `primaryKey`).
 * - `replacing`: not loaded by pipelines yet; publish refuses it.
 */
export type OxyAppPipelineDisposition =
  "append" | "replace" | "merge" | "replace_by_parent" | "replacing";

/**
 * A column type the page loader knows: Airway's `DataType` names, as its
 * `serde` reads them (`snake_case`), so `big_int`, not `bigint`. Airway's
 * `decimal` takes a precision and a scale and cannot be named by a string.
 */
export type OxyAppPipelineColumnType =
  | "text"
  | "double"
  | "bool"
  | "timestamp"
  | "date"
  | "time"
  | "big_int"
  | "binary"
  | "json"
  | "wei";

/** A column's hint: the type inference should not guess. */
export interface OxyAppPipelineColumn {
  /**
   * The column's type, e.g. `"big_int"`, so inference does not guess `varchar`
   * for an id. One of `text`, `double`, `bool`, `timestamp`, `date`, `time`,
   * `big_int`, `binary`, `json` or `wei`; publish refuses any other name.
   */
  dataType?: OxyAppPipelineColumnType;
}

/**
 * One resource of a pipeline: one root table, named by the resource, and the
 * child tables the normalizer makes from it (`<resource>__<child>`).
 */
export interface OxyAppPipelineResource {
  /** How the resource's rows are written. */
  disposition: OxyAppPipelineDisposition;
  /** The key a row is identified by. Required by `merge`. */
  primaryKey?: string[];
  /** The parent's key columns a `replace_by_parent` resource deletes by. */
  mergeKey?: string[];
  /** The column that orders versions of one row (`merge`: the newest wins). */
  versionColumn?: string;
  /** The column holding the row's business date: a backfill window replaces the rows whose value falls in it. */
  businessColumn?: string;
  /** Type hints by column name. */
  columns?: Record<string, OxyAppPipelineColumn>;
}

/**
 * The page limits a pipeline may raise. Each is at least 1 and at most the
 * platform ceiling; one left out takes the default.
 */
export interface OxyAppPipelineLimits {
  /**
   * Most records in one page. Default 5000, ceiling 25000.
   * @asType integer
   * @minimum 1
   * @maximum 25000
   */
  recordsPerPage?: number;
  /**
   * Most bytes in one page. Default 8 MiB (8388608), ceiling 16 MiB (16777216).
   * @asType integer
   * @minimum 1
   * @maximum 16777216
   */
  pageBytes?: number;
  /**
   * Most bytes in the cursor a page hands the next. Default 4 KiB (4096),
   * ceiling 16 KiB (16384).
   * @asType integer
   * @minimum 1
   * @maximum 16384
   */
  cursorBytes?: number;
}

/**
 * One pipeline: a source function pulls pages, and the platform loads each
 * into Airhouse and moves the cursor.
 */
export interface OxyAppPipelineManifest {
  /**
   * The source: the name of a function this manifest declares with
   * `"pipelineSource": true`. `builtin:<kind>` sources are refused in this
   * release.
   * @minLength 1
   */
  source: string;
  /** A built-in source's connector config. Refused with a function source, which reads its settings from `ctx.env`. */
  sourceConfig?: unknown;
  /** Where the pipeline loads. Only `"airhouse"` (the default). */
  destination?: string;
  /** A five-field cron. Absent: the pipeline runs only when asked. */
  schedule?: string;
  /** IANA time zone for `schedule`. Default: `UTC`. */
  timezone?: string;
  /** The page limits, each up to the platform ceiling. */
  limits?: OxyAppPipelineLimits;
  /** How many pages run at once. Only `"pipeline"` (the default): one page in flight per pipeline. */
  concurrency?: string;
  /** The tables the pipeline loads, keyed by table name. Run in name order. At least one. */
  resources: Record<string, OxyAppPipelineResource>;
}

/** The `pipelines` block: each pipeline, keyed by its name. */
export type OxyAppPipelinesManifest = Record<string, OxyAppPipelineManifest>;

/** `OxyAppManifest.pipelines`, declared here beside the block's rules. */
export interface OxyAppPipelinesField {
  /**
   * The manifest's `pipelines`: each pulls pages from a source function (one
   * that declares `"pipelineSource": true`) and loads them into the workspace's
   * Airhouse, moving its cursor page by page. Keyed by pipeline name: a
   * lowercase letter then up to 51 lowercase letters, digits or underscores; at
   * most 8.
   *
   * A source function is started only by its pipeline: it is never served over
   * HTTP (whatever `route` says), and publish refuses it with `schedule`,
   * `webhook`, `on`, `mail`, `task`, `callable`, `check` or `route: true`.
   *
   * Each resource is a table the pipeline creates and widens itself, so no
   * `airhouseMigrations` statement may create, alter or drop it (a view over it
   * is fine). A `replace` resource's table changes identity every run, so no
   * function may watch it with `on: { table }`; nor may one watch an `_aw_*`
   * table (the pipeline's ledger and fences).
   *
   * Publish refuses a key it does not know anywhere in this block, a `builtin:`
   * source, `sourceConfig` beside a function source, a destination other than
   * `"airhouse"`, a concurrency other than `"pipeline"`, a limit above its
   * ceiling, a pipeline with no resources, `merge` without `primaryKey`,
   * `replace_by_parent` without `mergeKey` or `primaryKey`, `replacing`, and a
   * column `dataType` the page loader does not know (`bigint`: use `big_int`).
   * `oxyc validate` and the Vite plugin say so first.
   */
  pipelines?: OxyAppPipelinesManifest;
}

/** `OxyAppFunctionManifest.pipelineSource`, declared here beside the rules it is checked by. */
export interface OxyAppPipelineSourceField {
  /**
   * This function is the source of a pipeline under the top-level `pipelines`:
   * the pipeline's page executor calls it for one page at a time and loads what
   * it returns. Only the pipeline starts it: it is never served over HTTP
   * (whatever `route` says), and publish refuses it with `schedule`, `webhook`,
   * `on`, `mail`, `task`, `callable`, `check` or `route: true`. Counts as an
   * invocation surface. Default false.
   */
  pipelineSource?: boolean;
}

/** A finding about `pipelines` or a `pipelineSource` function. */
export interface PipelineFinding {
  level: "error";
  /** Where, in `oxy-app.json`: `pipelines.github.limits.pageBytes`. */
  path: string;
  /** What is wrong and the fix, as publish says it. */
  message: string;
  /** The publish check's code. */
  check: PipelineCheckId;
}

/** The server's codes for a bad `pipelines` block or source function. */
export type PipelineCheckId =
  | "pipelines_too_many"
  | "pipeline_name_invalid"
  | "pipeline_builtin_not_supported"
  | "pipeline_source_config_with_function"
  | "pipeline_destination_not_supported"
  | "pipeline_concurrency_not_supported"
  | "pipeline_limit_out_of_range"
  | "pipeline_no_resources"
  | "pipeline_resource_name_invalid"
  | "pipeline_resource_needs_key"
  | "pipeline_replacing_not_supported"
  | "pipeline_column_type_unknown"
  | "pipeline_source_missing"
  | "pipeline_source_not_marked"
  | "pipeline_source_other_trigger"
  | "pipeline_internal_table_watched"
  | "pipeline_replace_table_watched";

/** At most this many pipelines per app. */
export const MAX_PIPELINES = 8;
/** The longest pipeline name: the fence table `_aw_fence__<pipeline>` is an identifier of at most 63 bytes. */
export const MAX_PIPELINE_NAME_LEN = 63 - "_aw_fence__".length;
/** The longest resource name: the `ctx.airhouse.append` table rule. */
export const MAX_RESOURCE_NAME_LEN = 63;
/** `^[a-z][a-z0-9_]{0,51}$`. */
export const PIPELINE_NAME_PATTERN = /^[a-z][a-z0-9_]*$/;
/** `^[a-z_][a-z0-9_]{0,62}$`, and not starting `_aw_`. */
export const RESOURCE_NAME_PATTERN = /^[a-z_][a-z0-9_]*$/;
/** The limits a pipeline gets when it names none. */
export const PIPELINE_DEFAULT_LIMITS = {
  recordsPerPage: 5000,
  pageBytes: 8 * 1024 * 1024,
  cursorBytes: 4 * 1024
} as const;
/** The most a pipeline may raise them to. */
export const PIPELINE_CEILING_LIMITS = {
  recordsPerPage: 25000,
  pageBytes: 16 * 1024 * 1024,
  cursorBytes: 16 * 1024
} as const;

/** The column types the page loader knows (`OxyAppPipelineColumnType`), in Airway's order. */
export const PIPELINE_COLUMN_TYPES: readonly OxyAppPipelineColumnType[] = [
  "text",
  "double",
  "bool",
  "timestamp",
  "date",
  "time",
  "big_int",
  "binary",
  "json",
  "wei"
];

/**
 * Names people write for a type the loader spells another way, keyed
 * lowercase, and the name to use instead. `decimal` / `numeric` have none: the
 * loader's decimal needs a precision and a scale.
 */
const PIPELINE_COLUMN_TYPE_ALIASES: ReadonlyMap<string, OxyAppPipelineColumnType> = new Map([
  ["bigint", "big_int"],
  ["int", "big_int"],
  ["int8", "big_int"],
  ["int64", "big_int"],
  ["integer", "big_int"],
  ["long", "big_int"],
  ["string", "text"],
  ["varchar", "text"],
  ["float", "double"],
  ["float8", "double"],
  ["float64", "double"],
  ["number", "double"],
  ["real", "double"],
  ["boolean", "bool"],
  ["datetime", "timestamp"],
  ["timestamptz", "timestamp"],
  ["bytes", "binary"],
  ["blob", "binary"],
  ["jsonb", "json"],
  ["object", "json"]
]);

/** Whether `name` is a column type the page loader knows. */
export const isPipelineColumnType = (name: string): name is OxyAppPipelineColumnType =>
  (PIPELINE_COLUMN_TYPES as readonly string[]).includes(name);

/** The type to use for an unknown column type `name`, if one is plain. */
export function suggestPipelineColumnType(name: string): OxyAppPipelineColumnType | undefined {
  const lower = name.toLowerCase();
  if (isPipelineColumnType(lower)) return lower;
  return PIPELINE_COLUMN_TYPE_ALIASES.get(lower);
}

const BUILTIN_PREFIX = "builtin:";
/** The keys that start a function some other way than its pipeline. */
const OTHER_DOORS = ["schedule", "webhook", "on", "mail", "task", "callable", "check"] as const;

type Rec = Record<string, unknown>;
const isRec = (v: unknown): v is Rec => typeof v === "object" && v !== null && !Array.isArray(v);
const q = (v: unknown) => JSON.stringify(v);

/** Whether `name` is a valid pipeline name. */
export const isValidPipelineName = (name: string): boolean =>
  name.length <= MAX_PIPELINE_NAME_LEN && PIPELINE_NAME_PATTERN.test(name);

/** Whether `name` is a valid resource (table) name. */
export const isValidPipelineResourceName = (name: string): boolean =>
  name.length <= MAX_RESOURCE_NAME_LEN &&
  RESOURCE_NAME_PATTERN.test(name) &&
  !name.startsWith("_aw_");

/** Whether a function's manifest entry says `"pipelineSource": true`. */
export const isPipelineSource = (spec: unknown): boolean =>
  isRec(spec) && spec.pipelineSource === true;

/** Every `pipelines` / `pipelineSource` problem of a raw manifest. Never throws. */
export function checkPipelines(raw: unknown): PipelineFinding[] {
  if (!isRec(raw)) return [];
  const out: PipelineFinding[] = [];
  const add: Add = (check, path, message, fix) => {
    out.push({ level: "error", path, check, message: `${message} ${fix}` });
  };
  const functions = isRec(raw.functions) ? raw.functions : {};
  const pipelines = isRec(raw.pipelines) ? raw.pipelines : {};
  const names = Object.keys(pipelines);
  if (names.length > MAX_PIPELINES) {
    add(
      "pipelines_too_many",
      "pipelines",
      `The manifest declares ${names.length} pipelines; an app may declare at most ${MAX_PIPELINES}.`,
      "Merge pipelines that pull from one source, or split the app."
    );
  }
  for (const name of names) {
    const spec = pipelines[name];
    if (isRec(spec)) checkPipeline(name, spec, functions, add);
  }
  const replace = replaceResources(pipelines);
  for (const [name, spec] of Object.entries(functions)) {
    if (!isRec(spec)) continue;
    if (isPipelineSource(spec)) checkSourceFunction(name, spec, add);
    checkWatches(name, spec, replace, add);
  }
  return out;
}

type Add = (check: PipelineCheckId, path: string, message: string, fix: string) => void;

/** Every `replace` resource's name, lowercased, across the pipelines. */
function replaceResources(pipelines: Rec): string[] {
  const out: string[] = [];
  for (const spec of Object.values(pipelines)) {
    const resources = isRec(spec) && isRec(spec.resources) ? spec.resources : {};
    for (const [resource, r] of Object.entries(resources)) {
      if (isRec(r) && r.disposition === "replace") out.push(resource.toLowerCase());
    }
  }
  return out;
}

/** No `on: { table }` of function `name` names an `_aw_*` table or a `replace` resource's. */
function checkWatches(name: string, spec: Rec, replace: string[], add: Add): void {
  for (const watch of watchedTables(spec)) {
    const path = `functions.${name}.${watch.at}`;
    if (watch.table.startsWith("_aw_")) {
      add(
        "pipeline_internal_table_watched",
        path,
        `Function ${q(name)} watches ${q(watch.table)}. \`_aw_*\` tables are a pipeline's ledger and fences, not app tables, and a fence changes on every page.`,
        `Watch the pipeline's own tables in functions.${name}.on instead.`
      );
      continue;
    }
    const resource = replace.find((r) => ownedBy(watch.table, r));
    if (resource === undefined) continue;
    add(
      "pipeline_replace_table_watched",
      path,
      `Function ${q(name)} watches ${q(watch.table)}, a table of the replace resource ${q(resource)}. A replace run swaps a new table in at its end, so the table changes identity every run and the watch would break.`,
      `Watch a view over the table instead, or give ${q(resource)} another disposition.`
    );
  }
}

function checkPipeline(name: string, spec: Rec, functions: Rec, add: Add): void {
  if (!isValidPipelineName(name)) {
    add(
      "pipeline_name_invalid",
      `pipelines.${name}`,
      `Pipeline ${q(name)} is not a valid name: a lowercase letter, then up to ${MAX_PIPELINE_NAME_LEN - 1} lowercase letters, digits or underscores.`,
      `Rename pipelines.${name}.`
    );
  }
  checkSource(name, spec, functions, add);
  checkRunSettings(name, spec, add);
  checkLimits(name, spec.limits, add);
  if (!isRec(spec.resources)) return;
  const resources = Object.entries(spec.resources);
  if (resources.length === 0) {
    add(
      "pipeline_no_resources",
      `pipelines.${name}.resources`,
      `Pipeline ${q(name)} declares no resources.`,
      `Add at least one resource under pipelines.${name}.resources.`
    );
  }
  for (const [resource, r] of resources) checkResource(name, resource, r, add);
}

/** `destination` and `concurrency`: only the values v1 runs. */
function checkRunSettings(name: string, spec: Rec, add: Add): void {
  const { destination, concurrency } = spec;
  if (typeof destination === "string" && destination !== "airhouse") {
    add(
      "pipeline_destination_not_supported",
      `pipelines.${name}.destination`,
      `Pipeline ${q(name)} names destination ${q(destination)}; this release loads into "airhouse" only.`,
      `Set pipelines.${name}.destination to "airhouse", or remove it.`
    );
  }
  if (typeof concurrency === "string" && concurrency !== "pipeline") {
    add(
      "pipeline_concurrency_not_supported",
      `pipelines.${name}.concurrency`,
      `Pipeline ${q(name)} sets concurrency ${q(concurrency)}; this release runs one page at a time per pipeline ("pipeline").`,
      `Set pipelines.${name}.concurrency to "pipeline", or remove it.`
    );
  }
}

/** Each written limit is at least 1 and at most the ceiling. A non-integer is the schema's to say. */
function checkLimits(name: string, limits: unknown, add: Add): void {
  if (!isRec(limits)) return;
  for (const key of ["recordsPerPage", "pageBytes", "cursorBytes"] as const) {
    const value = limits[key];
    const ceiling = PIPELINE_CEILING_LIMITS[key];
    if (typeof value !== "number" || !Number.isInteger(value)) continue;
    if (value >= 1 && value <= ceiling) continue;
    add(
      "pipeline_limit_out_of_range",
      `pipelines.${name}.limits.${key}`,
      `Pipeline ${q(name)} sets limits.${key} to ${value}; it must be between 1 and the platform ceiling, ${ceiling}.`,
      `Set pipelines.${name}.limits.${key} to at most ${ceiling}.`
    );
  }
}

function checkSource(name: string, spec: Rec, functions: Rec, add: Add): void {
  const source = spec.source;
  if (typeof source !== "string") return;
  const at = `pipelines.${name}.source`;
  if (source.startsWith(BUILTIN_PREFIX)) {
    const kind = source.slice(BUILTIN_PREFIX.length);
    const message =
      kind === "postgres_cdc"
        ? `Pipeline ${q(name)} names \`builtin:postgres_cdc\`. CDC stays on the Airway runner in this release (pipelines design D4).`
        : `Pipeline ${q(name)} names ${q(source)}. Built-in sources run as pages in a later release; this one runs function sources only.`;
    add(
      "pipeline_builtin_not_supported",
      at,
      message,
      `Point pipelines.${name}.source at a function that declares "pipelineSource": true, or keep the pipeline in a \`.airway.yml\`.`
    );
    return;
  }
  if (spec.sourceConfig !== undefined && spec.sourceConfig !== null) {
    add(
      "pipeline_source_config_with_function",
      `pipelines.${name}.sourceConfig`,
      `Pipeline ${q(name)} sets \`sourceConfig\` with a function source; only a built-in reads it.`,
      `Remove pipelines.${name}.sourceConfig; a function source reads its settings from ctx.env.`
    );
  }
  if (source === "") return; // the schema's: a non-empty string
  if (!Object.keys(functions).includes(source)) {
    add(
      "pipeline_source_missing",
      at,
      `Pipeline ${q(name)} names source function ${q(source)}, which the manifest does not declare.`,
      `Declare functions.${source} with "pipelineSource": true, or fix pipelines.${name}.source.`
    );
  } else if (!isPipelineSource(functions[source])) {
    add(
      "pipeline_source_not_marked",
      at,
      `Pipeline ${q(name)} names function ${q(source)}, which does not say "pipelineSource": true.`,
      `Add "pipelineSource": true to functions.${source}.`
    );
  }
}

const keyOf = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);

function checkResource(pipeline: string, name: string, r: unknown, add: Add): void {
  const at = `pipelines.${pipeline}.resources.${name}`;
  if (!isValidPipelineResourceName(name)) {
    add(
      "pipeline_resource_name_invalid",
      at,
      `Resource ${q(name)} of pipeline ${q(pipeline)} is not a valid table name: a lowercase letter or underscore, then up to 62 lowercase letters, digits or underscores, and not starting with \`_aw_\`.`,
      `Rename ${at}.`
    );
  }
  if (!isRec(r)) return;
  checkColumns(at, pipeline, name, r.columns, add);
  const disposition = r.disposition;
  const primaryKey = keyOf(r.primaryKey);
  const mergeKey = keyOf(r.mergeKey);
  if ((disposition === "merge" || disposition === "replacing") && primaryKey.length === 0) {
    add(
      "pipeline_resource_needs_key",
      `${at}.primaryKey`,
      `Resource ${q(name)} of pipeline ${q(pipeline)} is \`${disposition}\` with no primaryKey. Without a key every page would append, and a replayed page would load twice.`,
      `Set ${at}.primaryKey, or make the resource \`append\`.`
    );
  } else if (
    disposition === "replace_by_parent" &&
    mergeKey.length === 0 &&
    primaryKey.length === 0
  ) {
    add(
      "pipeline_resource_needs_key",
      `${at}.mergeKey`,
      `Resource ${q(name)} of pipeline ${q(pipeline)} is \`replace_by_parent\` with no mergeKey or primaryKey to delete by.`,
      `Set ${at}.mergeKey to the parent's key columns.`
    );
  } else if (disposition === "replacing") {
    add(
      "pipeline_replacing_not_supported",
      `${at}.disposition`,
      `Resource ${q(name)} of pipeline ${q(pipeline)} is \`replacing\`, which pipelines do not load yet: its end-of-run fold is not fenced.`,
      `Make ${at} \`merge\` with the same primaryKey and versionColumn.`
    );
  }
}

/** Each column's `dataType` is a name the page loader knows. A non-string is the schema's to say. */
function checkColumns(
  at: string,
  pipeline: string,
  resource: string,
  columns: unknown,
  add: Add
): void {
  if (!isRec(columns)) return;
  for (const [column, c] of Object.entries(columns)) {
    if (!isRec(c) || typeof c.dataType !== "string" || isPipelineColumnType(c.dataType)) continue;
    const path = `${at}.columns.${column}.dataType`;
    const known = PIPELINE_COLUMN_TYPES.join(", ");
    const suggestion = suggestPipelineColumnType(c.dataType);
    add(
      "pipeline_column_type_unknown",
      path,
      `Column ${q(column)} of resource ${q(resource)} of pipeline ${q(pipeline)} names type ${q(c.dataType)}, which the page loader does not know. It knows ${known}.`,
      suggestion === undefined
        ? `Set ${path} to one of those, or remove it to let the loader infer the type.`
        : `\`${c.dataType}\` → use \`${suggestion}\`: set ${path} to ${q(suggestion)}.`
    );
  }
}

/** A key that is present and not `null` or `false`. */
const declares = (spec: Rec, key: string): boolean =>
  spec[key] !== undefined && spec[key] !== null && spec[key] !== false;

function checkSourceFunction(name: string, spec: Rec, add: Add): void {
  for (const key of OTHER_DOORS) {
    if (!declares(spec, key)) continue;
    add(
      "pipeline_source_other_trigger",
      `functions.${name}.${key}`,
      `Function ${q(name)} is a pipeline source and also declares \`${key}\`. A source is started only by its pipeline, which loads what it returns and moves the cursor; started any other way, a page would be pulled and dropped.`,
      `Remove functions.${name}.${key}, or move that work to another function.`
    );
  }
  if (spec.route === true) {
    add(
      "pipeline_source_other_trigger",
      `functions.${name}.route`,
      `Function ${q(name)} is a pipeline source and says \`route: true\`. A source is never served over HTTP.`,
      `Remove functions.${name}.route.`
    );
  }
}

/**
 * The tables a function's `on` watches: each `{ table }` entry's last segment
 * (after the last `.` or `:`), with the path the entry sits at.
 */
function watchedTables(spec: Rec): Array<{ table: string; at: string }> {
  const on = spec.on;
  const entries: Array<{ entry: unknown; at: string }> = Array.isArray(on)
    ? on.map((entry, i) => ({ entry, at: `on.${i}.table` }))
    : isRec(on)
      ? [{ entry: on, at: "on.table" }]
      : [];
  const out: Array<{ table: string; at: string }> = [];
  for (const { entry, at } of entries) {
    if (!isRec(entry) || typeof entry.table !== "string") continue;
    const parts = entry.table.split(/[.:]/);
    out.push({ table: parts[parts.length - 1] ?? entry.table, at });
  }
  return out;
}

/** Whether `table` is `resource`'s root or a child its normalizer could make (`<resource>__*`), case-insensitively. */
function ownedBy(table: string, resource: string): boolean {
  const t = table.toLowerCase();
  const r = resource.toLowerCase();
  return t === r || (t.startsWith(r) && t.slice(r.length).startsWith("__"));
}

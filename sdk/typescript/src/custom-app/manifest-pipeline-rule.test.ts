import { describe, expect, it } from "vitest";
import {
  checkPipelines,
  PIPELINE_COLUMN_TYPES,
  type PipelineCheckId,
  suggestPipelineColumnType
} from "./manifest-pipeline-rule";
import { validateOxyAppManifest } from "./manifest-validate";

type Rec = Record<string, unknown>;

/** A manifest with one good pipeline, `github`, sourced from `pull-github`. */
const base = (over: { pipeline?: Rec; functions?: Rec; pipelines?: Rec } = {}): Rec => ({
  schemaVersion: 2,
  slug: "x",
  functions: {
    "pull-github": { pipelineSource: true, timeoutSeconds: 120 },
    ...over.functions
  },
  pipelines: over.pipelines ?? {
    github: {
      source: "pull-github",
      destination: "airhouse",
      schedule: "*/30 * * * *",
      limits: { recordsPerPage: 5000, pageBytes: 8388608, cursorBytes: 4096 },
      concurrency: "pipeline",
      resources: {
        issues: { disposition: "merge", primaryKey: ["id"], versionColumn: "updated_at" }
      },
      ...over.pipeline
    }
  }
});

const errors = (raw: Rec) =>
  validateOxyAppManifest(raw)
    .filter((i) => i.level === "error")
    .map((i) => `${i.path}: ${i.message}`);

/** The one code `checkPipelines` gives, at `path`. */
const only = (raw: Rec): Array<[PipelineCheckId, string]> =>
  checkPipelines(raw).map((f) => [f.check, f.path]);

describe("pipelines", () => {
  it("accepts a good pipeline and its source", () => {
    expect(errors(base())).toEqual([]);
    expect(
      errors(
        base({
          pipeline: {
            sourceConfig: null,
            limits: { recordsPerPage: 25000, pageBytes: 16777216, cursorBytes: 16384 },
            resources: {
              issues: {
                disposition: "append",
                columns: Object.fromEntries(
                  PIPELINE_COLUMN_TYPES.map((dataType) => [`c_${dataType}`, { dataType }])
                )
              },
              snapshot: { disposition: "replace", businessColumn: "day" },
              comments: { disposition: "replace_by_parent", mergeKey: ["issue_id"] },
              labels: { disposition: "replace_by_parent", primaryKey: ["id"] },
              _misc: { disposition: "append" }
            }
          }
        })
      )
    ).toEqual([]);
  });

  it("pipelines_too_many: at most 8", () => {
    const pipelines: Rec = {};
    for (let i = 0; i < 9; i++) {
      pipelines[`p${i}`] = { source: "pull-github", resources: { t: { disposition: "append" } } };
    }
    expect(only(base({ pipelines }))).toEqual([["pipelines_too_many", "pipelines"]]);
    delete pipelines.p8;
    expect(only(base({ pipelines }))).toEqual([]);
  });

  it("pipeline_name_invalid", () => {
    const good = { source: "pull-github", resources: { t: { disposition: "append" } } };
    for (const name of ["GitHub", "1st", "_x", "a-b", "a".repeat(53)]) {
      expect(only(base({ pipelines: { [name]: good } })), name).toEqual([
        ["pipeline_name_invalid", `pipelines.${name}`]
      ]);
    }
    expect(only(base({ pipelines: { ["a".repeat(52)]: good } }))).toEqual([]);
    expect(errors(base({ pipelines: { GitHub: good } }))[0]).toBe(
      'pipelines.GitHub: Pipeline "GitHub" is not a valid name: a lowercase letter, then up to 51 lowercase letters, digits or underscores. Rename pipelines.GitHub.'
    );
  });

  it("pipeline_builtin_not_supported, with CDC's own sentence", () => {
    expect(only(base({ pipeline: { source: "builtin:stripe" } }))).toEqual([
      ["pipeline_builtin_not_supported", "pipelines.github.source"]
    ]);
    const cdc = errors(base({ pipeline: { source: "builtin:postgres_cdc", sourceConfig: {} } }));
    expect(cdc).toHaveLength(1);
    expect(cdc[0]).toContain("CDC stays on the Airway runner");
  });

  it("pipeline_source_config_with_function", () => {
    expect(only(base({ pipeline: { sourceConfig: { token: "x" } } }))).toEqual([
      ["pipeline_source_config_with_function", "pipelines.github.sourceConfig"]
    ]);
  });

  it("pipeline_destination_not_supported", () => {
    expect(only(base({ pipeline: { destination: "clickhouse" } }))).toEqual([
      ["pipeline_destination_not_supported", "pipelines.github.destination"]
    ]);
  });

  it("pipeline_concurrency_not_supported", () => {
    expect(only(base({ pipeline: { concurrency: "resource" } }))).toEqual([
      ["pipeline_concurrency_not_supported", "pipelines.github.concurrency"]
    ]);
  });

  it("pipeline_limit_out_of_range, in publish's words over the schema's", () => {
    for (const [key, value] of [
      ["recordsPerPage", 0],
      ["recordsPerPage", 25001],
      ["pageBytes", 16777217],
      ["cursorBytes", 16385]
    ] as const) {
      expect(only(base({ pipeline: { limits: { [key]: value } } })), `${key}=${value}`).toEqual([
        ["pipeline_limit_out_of_range", `pipelines.github.limits.${key}`]
      ]);
    }
    expect(errors(base({ pipeline: { limits: { recordsPerPage: 30000 } } }))).toEqual([
      'pipelines.github.limits.recordsPerPage: Pipeline "github" sets limits.recordsPerPage to 30000; it must be between 1 and the platform ceiling, 25000. Set pipelines.github.limits.recordsPerPage to at most 25000.'
    ]);
    // A non-integer is the schema's.
    expect(errors(base({ pipeline: { limits: { pageBytes: 1.5 } } }))).toEqual([
      "pipelines.github.limits.pageBytes: `pipelines.github.limits.pageBytes` must be an integer in [1, 16777216]"
    ]);
  });

  it("pipeline_no_resources", () => {
    expect(only(base({ pipeline: { resources: {} } }))).toEqual([
      ["pipeline_no_resources", "pipelines.github.resources"]
    ]);
  });

  it("pipeline_resource_name_invalid", () => {
    for (const name of ["Issues", "1x", "_aw_fence", "a-b", "a".repeat(64)]) {
      expect(
        only(base({ pipeline: { resources: { [name]: { disposition: "append" } } } })),
        name
      ).toEqual([["pipeline_resource_name_invalid", `pipelines.github.resources.${name}`]]);
    }
  });

  it("pipeline_resource_needs_key", () => {
    const res = (r: Rec) => only(base({ pipeline: { resources: { t: r } } }));
    expect(res({ disposition: "merge" })).toEqual([
      ["pipeline_resource_needs_key", "pipelines.github.resources.t.primaryKey"]
    ]);
    expect(res({ disposition: "merge", primaryKey: [] })).toEqual([
      ["pipeline_resource_needs_key", "pipelines.github.resources.t.primaryKey"]
    ]);
    expect(res({ disposition: "replacing" })).toEqual([
      ["pipeline_resource_needs_key", "pipelines.github.resources.t.primaryKey"]
    ]);
    expect(res({ disposition: "replace_by_parent" })).toEqual([
      ["pipeline_resource_needs_key", "pipelines.github.resources.t.mergeKey"]
    ]);
  });

  it("pipeline_replacing_not_supported", () => {
    expect(
      only(
        base({
          pipeline: { resources: { t: { disposition: "replacing", primaryKey: ["id"] } } }
        })
      )
    ).toEqual([["pipeline_replacing_not_supported", "pipelines.github.resources.t.disposition"]]);
  });

  describe("pipeline_column_type_unknown", () => {
    const withType = (dataType: unknown) =>
      base({
        pipeline: {
          resources: { issues: { disposition: "append", columns: { id: { dataType } } } }
        }
      });
    const at = "pipelines.github.resources.issues.columns.id.dataType";

    it("accepts exactly the loader's names", () => {
      // Airway's `DataType` names (serde `snake_case`), as the page loader
      // parses a column's `dataType`.
      expect(PIPELINE_COLUMN_TYPES).toEqual([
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
      ]);
      for (const t of PIPELINE_COLUMN_TYPES) expect(errors(withType(t)), t).toEqual([]);
    });

    it("refuses `bigint` with one error that names `big_int`, in place of the schema's", () => {
      expect(only(withType("bigint"))).toEqual([["pipeline_column_type_unknown", at]]);
      expect(errors(withType("bigint"))).toEqual([
        `${at}: Column "id" of resource "issues" of pipeline "github" names type "bigint", which the page loader does not know. It knows text, double, bool, timestamp, date, time, big_int, binary, json, wei. \`bigint\` → use \`big_int\`: set ${at} to "big_int".`
      ]);
    });

    it("suggests the loader's name for common aliases and other cases", () => {
      for (const [given, want] of [
        ["BIGINT", "big_int"],
        ["integer", "big_int"],
        ["int64", "big_int"],
        ["string", "text"],
        ["varchar", "text"],
        ["float", "double"],
        ["boolean", "bool"],
        ["datetime", "timestamp"],
        ["jsonb", "json"],
        ["Text", "text"]
      ] as const) {
        expect(suggestPipelineColumnType(given), given).toBe(want);
        expect(errors(withType(given))[0], given).toContain(`use \`${want}\``);
      }
    });

    it("without a plain alternative, lists the names and says it may be removed", () => {
      for (const t of ["decimal", "uuid", "toString", ""]) {
        expect(suggestPipelineColumnType(t), t).toBeUndefined();
        expect(only(withType(t)), t).toEqual([["pipeline_column_type_unknown", at]]);
        expect(errors(withType(t))[0], t).toContain(
          "or remove it to let the loader infer the type"
        );
      }
    });

    it("leaves a non-string to the schema", () => {
      expect(only(withType(8))).toEqual([]);
      expect(errors(withType(8))).toHaveLength(1);
    });
  });

  it("pipeline_source_missing", () => {
    expect(only(base({ pipeline: { source: "pull-gitlab" } }))).toEqual([
      ["pipeline_source_missing", "pipelines.github.source"]
    ]);
  });

  it("pipeline_source_not_marked", () => {
    for (const spec of [{ route: false, schedule: "0 * * * *" }, { pipelineSource: false }]) {
      expect(
        only(base({ functions: { plain: spec }, pipeline: { source: "plain" } })),
        JSON.stringify(spec)
      ).toEqual([["pipeline_source_not_marked", "pipelines.github.source"]]);
    }
  });

  it("pipeline_source_other_trigger: any other door, and route: true", () => {
    const doors: Rec = {
      schedule: "* * * * *",
      webhook: { secretVar: "K", signatureHeader: "x-sig" },
      on: [],
      mail: {},
      task: true,
      callable: true,
      check: true
    };
    for (const [key, value] of Object.entries(doors)) {
      expect(
        only(base({ functions: { "pull-github": { pipelineSource: true, [key]: value } } })),
        key
      ).toEqual([["pipeline_source_other_trigger", `functions.pull-github.${key}`]]);
    }
    expect(
      only(base({ functions: { "pull-github": { pipelineSource: true, route: true } } }))
    ).toEqual([["pipeline_source_other_trigger", "functions.pull-github.route"]]);
    // null and false are not declared.
    expect(
      only(
        base({
          functions: { "pull-github": { pipelineSource: true, task: false, schedule: null } }
        })
      )
    ).toEqual([]);
    // The validator says it once, in publish's words.
    expect(
      errors(base({ functions: { "pull-github": { pipelineSource: true, route: true } } }))
    ).toEqual([
      'functions.pull-github.route: Function "pull-github" is a pipeline source and says `route: true`. A source is never served over HTTP. Remove functions.pull-github.route.'
    ]);
  });

  it("pipeline_internal_table_watched, with or without pipelines", () => {
    const watcher = { on: { table: "app_x._aw_fence__github" } };
    expect(only({ functions: { w: watcher } })).toEqual([
      ["pipeline_internal_table_watched", "functions.w.on.table"]
    ]);
    expect(
      only({ functions: { w: { on: ["x/a.b", { table: "pokehouse:s._aw_pages" }] } } })
    ).toEqual([["pipeline_internal_table_watched", "functions.w.on.1.table"]]);
  });

  it("pipeline_replace_table_watched: the root and its children, any case", () => {
    const m = (table: string) =>
      base({
        functions: { w: { on: { table } } },
        pipeline: { resources: { snapshot: { disposition: "replace" } } }
      });
    for (const table of ["app_x.snapshot", "db:app_x.snapshot__lines", "app_x.Snapshot"]) {
      expect(only(m(table)), table).toEqual([
        ["pipeline_replace_table_watched", "functions.w.on.table"]
      ]);
    }
    expect(only(m("app_x.snapshots"))).toEqual([]);
    expect(only(m("app_x.snapshot_lines"))).toEqual([]);
  });

  it("refuses an unknown key anywhere in the block, as publish does", () => {
    for (const [pipeline, path] of [
      [{ sorce: "pull-github" }, "pipelines.github.sorce"],
      [{ limits: { records: 1 } }, "pipelines.github.limits.records"],
      [
        { resources: { t: { disposition: "merge", primary_key: ["id"], primaryKey: ["id"] } } },
        "pipelines.github.resources.t.primary_key"
      ],
      [
        { resources: { t: { disposition: "append", columns: { id: { type: "bigint" } } } } },
        "pipelines.github.resources.t.columns.id.type"
      ]
    ] as const) {
      const found = validateOxyAppManifest(base({ pipeline }));
      expect(found, path).toContainEqual(
        expect.objectContaining({
          level: "error",
          path,
          message: expect.stringContaining("pipelines_invalid")
        })
      );
    }
    // sourceConfig is open: its keys are a built-in's.
    expect(
      validateOxyAppManifest(
        base({ pipeline: { source: "builtin:x", sourceConfig: { a: 1 } } })
      ).filter((i) => i.path.startsWith("pipelines.github.sourceConfig"))
    ).toEqual([]);
  });

  it("refuses a value of the wrong shape", () => {
    expect(errors(base({ pipeline: { resources: { t: { disposition: "scd2" } } } }))).toEqual([
      'pipelines.github.resources.t.disposition: `pipelines.github.resources.t.disposition` must be "append", "replace", "merge", "replace_by_parent" or "replacing"'
    ]);
    expect(
      errors({ schemaVersion: 2, slug: "x", pipelines: { github: { source: "f" } } })
    ).toContainEqual("pipelines.github.resources: `pipelines.github.resources` is required");
  });
});

describe("pipelineSource as an invocation surface", () => {
  const fns = (spec: Rec) => errors({ schemaVersion: 2, slug: "x", functions: { src: spec } });

  it("counts as a surface, with or without route: false", () => {
    expect(fns({ pipelineSource: true })).toEqual([]);
    expect(fns({ pipelineSource: true, route: false })).toEqual([]);
  });

  it("is never served over HTTP, so a device cannot reach it", () => {
    expect(fns({ pipelineSource: true, devices: true })).toEqual([
      'functions.src.devices: function "src" declares `devices: true` but its route is off: a device calls a function through its route'
    ]);
  });

  it("pipelineSource: false is no surface", () => {
    expect(fns({ pipelineSource: false, route: false })).toEqual([
      'functions.src: function "src" must enable at least one of route/schedule/airwayStep/webhook/mail/pipelineSource'
    ]);
  });
});

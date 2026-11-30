// @vitest-environment jsdom

/**
 * Pins what an artifact row shows for each tool call: its icon, label and
 * one-line preview, and whether it reads as an error. `getToolDisplay` is
 * private to `AnalyticsStepRow.tsx`, so this drives it through the exported
 * `TraceItemRow`, which renders exactly those four things.
 */

import {
  BookOpenIcon,
  BugIcon,
  ChartBarIcon,
  ChatCenteredIcon,
  DatabaseIcon,
  FileSearchIcon,
  FileTextIcon,
  FlaskIcon,
  FolderPlusIcon,
  GitBranchIcon,
  GitMergeIcon,
  LightningIcon,
  MagnifyingGlassIcon,
  NetworkIcon,
  NotePencilIcon,
  PlantIcon,
  ScanIcon,
  ShieldCheckIcon,
  StackIcon,
  TableIcon,
  TextAlignLeftIcon,
  TrashIcon,
  WrenchIcon
} from "@phosphor-icons/react";
import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ArtifactItem } from "@/hooks/analyticsSteps";
import { TraceItemRow } from "./AnalyticsStepRow";

afterEach(cleanup);

/** An artifact for one tool call; a string input or output is sent as is. */
function artifact(
  toolName: string,
  input: unknown,
  output?: unknown,
  extra: Partial<ArtifactItem> = {}
): ArtifactItem {
  const encode = (v: unknown) => (typeof v === "string" ? v : JSON.stringify(v));
  return {
    kind: "artifact",
    id: "tool-1",
    toolName,
    toolInput: encode(input),
    toolOutput: output === undefined ? undefined : encode(output),
    isStreaming: false,
    ...extra
  };
}

/** The paths an icon draws, which tell one icon from another. */
function iconShape(Icon: React.ElementType): string {
  const { container, unmount } = render(<Icon />);
  const shape = container.querySelector("svg")?.innerHTML ?? "";
  unmount();
  return shape;
}

function display(item: ArtifactItem) {
  const { container } = render(
    <TraceItemRow item={item} onSelect={vi.fn()} border='border-muted' />
  );
  const button = container.querySelector("button");
  if (!button) throw new Error("no row rendered");
  const [label, preview] = Array.from(button.querySelectorAll(":scope > span"));
  const result = {
    icon: button.querySelector("svg")?.innerHTML ?? "",
    label: label?.textContent,
    preview: preview?.textContent,
    isError: label?.className.includes("text-destructive") ?? false
  };
  cleanup();
  return result;
}

/** `[toolInput, toolOutput, expected preview]`. */
type Example = [input: unknown, output: unknown, preview: string];

const LONG = "x".repeat(70);
const LONG_60 = `${"x".repeat(60)}…`;
const P35 = "p".repeat(35);
const DIR = { operation: "create", path: "d" };

/** The file tools take `file_path`, else `path`, else show `?`. */
const PATH_EXAMPLES: Example[] = [
  [{ file_path: "f", path: "p" }, undefined, "f"],
  [{ path: "p" }, undefined, "p"],
  [{}, undefined, "?"]
];

/** Per tool: the icon and label every call shows, and the previews its inputs produce. */
const TOOLS: [tool: string, icon: React.ElementType, label: string, examples: Example[]][] = [
  // React runs
  [
    "search",
    MagnifyingGlassIcon,
    "Search",
    [
      [{ pattern: "rev" }, undefined, "rev"],
      [{}, undefined, "…"],
      [{ pattern: LONG }, undefined, LONG_60],
      [JSON.stringify(JSON.stringify({ pattern: "twice" })), undefined, "twice"],
      ["[1,2]", undefined, "…"],
      ["{nope", undefined, "…"]
    ]
  ],
  [
    "read",
    FileTextIcon,
    "Read",
    [
      [{ path: "a/b.yml" }, undefined, "a/b.yml"],
      [{}, undefined, "…"]
    ]
  ],
  [
    "query",
    DatabaseIcon,
    "Query",
    [
      [{ sql: "  SELECT 1\nFROM t" }, undefined, "SELECT 1"],
      [
        { semantic: { measures: ["m1", 3, "m2"], dimensions: ["d"] } },
        undefined,
        "semantic: m1, m2"
      ],
      [{ semantic: { measures: [], dimensions: ["d1", "d2"] } }, undefined, "semantic: d1, d2"],
      [{ semantic: {} }, undefined, "semantic query"],
      [{}, undefined, "…"]
    ]
  ],

  // Ask user
  [
    "ask_user",
    ChatCenteredIcon,
    "Ask User",
    [
      [
        { question: "Q".repeat(40) },
        { answer: "A".repeat(40) },
        `${"Q".repeat(30)}… → ${"A".repeat(30)}…`
      ],
      [{ prompt: "Which region?" }, undefined, "Which region?"],
      [{ question: "q", prompt: "p" }, undefined, "q"],
      [{}, undefined, "Asking user…"]
    ]
  ],

  // Clarifying
  [
    "search_catalog",
    MagnifyingGlassIcon,
    "Search Catalog",
    [
      [{ queries: ["a", "b"] }, undefined, "a, b"],
      [{}, undefined, "Search catalog"]
    ]
  ],
  [
    "get_metric_definition",
    StackIcon,
    "Metric Definition",
    [
      [{ metric: LONG }, undefined, LONG],
      [{}, undefined, "—"]
    ]
  ],
  [
    "search_automations",
    MagnifyingGlassIcon,
    "Search Automations",
    [[{ query: "daily" }, undefined, "daily"]]
  ],
  [
    "search_procedures",
    MagnifyingGlassIcon,
    "Search Automations",
    [[{}, undefined, "Search automations"]]
  ],

  // Specifying
  [
    "get_join_path",
    GitMergeIcon,
    "Join Path",
    [
      [{ from_entity: "orders", to_entity: "users" }, undefined, "orders → users"],
      [{}, undefined, "? → ?"]
    ]
  ],
  [
    "sample_columns",
    TableIcon,
    "Sample Columns",
    [
      [{ columns: [{ table: "t", column: "c" }, {}] }, undefined, "t.c, ?.?"],
      [{}, undefined, "?"]
    ]
  ],
  [
    "propose_semantic_query",
    GitMergeIcon,
    "Semantic Query",
    [
      [{ measures: ["m1", "m2"], dimensions: ["d1", "d2"] }, undefined, "m1, m2, d1"],
      [{}, undefined, "Semantic query"]
    ]
  ],
  [
    "compile_semantic_query",
    GitBranchIcon,
    "Compile Semantic Query",
    [
      [{}, undefined, "Compiled"],
      [{}, { success: true, error: "ignored" }, "Compiled"],
      [{}, { success: false, error: "bad measure" }, "bad measure"],
      [{}, { success: false }, "Compile failed"]
    ]
  ],

  // Solving / interpreting
  [
    "execute_preview",
    DatabaseIcon,
    "Preview Query",
    [
      [{ sql: " SELECT 2\nFROM x" }, undefined, "SELECT 2"],
      [{}, undefined, ""]
    ]
  ],
  [
    "render_chart",
    ChartBarIcon,
    "Render Chart",
    [
      [{ chart_type: "bar_chart", title: "Revenue" }, undefined, "Revenue · bar_chart"],
      [{}, undefined, "chart"]
    ]
  ],

  // Builder tools
  [
    "file_change",
    NotePencilIcon,
    "Propose Change",
    [
      [{ file_path: "a.yml" }, undefined, "Create a.yml"],
      [{ file_path: "a.yml", old_content: "" }, undefined, "Update a.yml"],
      [{ file_path: "a.yml", delete: true, old_content: "x" }, undefined, "Delete a.yml"],
      [{ file_path: P35 }, { status: "accepted" }, `Create ${P35.slice(0, 30)}… · accepted`],
      [{ file_path: P35 }, { status: "awaiting_response" }, `Create ${P35}`],
      [{}, undefined, "Create ?"]
    ]
  ],
  ["write_file", NotePencilIcon, "Write File", PATH_EXAMPLES],
  ["edit_file", NotePencilIcon, "Edit File", PATH_EXAMPLES],
  ["delete_file", TrashIcon, "Delete File", PATH_EXAMPLES],
  [
    "read_file",
    FileTextIcon,
    "Read File",
    [
      ...PATH_EXAMPLES,
      [{ path: "r".repeat(40) }, { total_lines: 12 }, `${"r".repeat(35)}… · 12 lines`]
    ]
  ],
  [
    "search_files",
    FileSearchIcon,
    "Search Files",
    [
      [{ pattern: "*.yml" }, { count: 3, files: [1] }, "*.yml · 3 files"],
      [{ pattern: "*.yml" }, { files: ["a", "b"] }, "*.yml · 2 files"],
      [{ pattern: "*.yml" }, undefined, "*.yml"],
      [{}, undefined, "?"]
    ]
  ],
  [
    "lookup_schema",
    BookOpenIcon,
    "Lookup Schema",
    [
      [{ object_name: "orders" }, undefined, "orders"],
      [{}, undefined, "?"]
    ]
  ],
  [
    "run_tests",
    FlaskIcon,
    "Run Tests",
    [
      [{}, undefined, "All tests"],
      [{ file_path: "a.test.yml" }, { tests_run: 4 }, "a.test.yml · 4 run"]
    ]
  ],
  [
    "validate_project",
    ShieldCheckIcon,
    "Validate Project",
    [
      [{}, undefined, "Whole project"],
      [{ file_path: "a.yml" }, { valid: true, error_count: 3 }, "a.yml · Valid"],
      [{}, { valid: false, error_count: 2, errors: [1] }, "Whole project · 2 errors"],
      [{}, { errors: ["e"] }, "Whole project · 1 errors"],
      [{}, {}, "Whole project · Errors found"]
    ]
  ],
  [
    "search_text",
    MagnifyingGlassIcon,
    "Search Text",
    [
      [
        { pattern: "foo", file_glob: "*.sql" },
        { count: 5, truncated: true },
        "foo in *.sql · 5+ matches"
      ],
      [{ pattern: "foo" }, { count: 1 }, "foo · 1 matches"],
      [{ pattern: "s".repeat(45), file_glob: "*.sql" }, undefined, `${"s".repeat(40)}… in *.sql`],
      [{}, undefined, "?"]
    ]
  ],
  [
    "execute_sql",
    DatabaseIcon,
    "Execute SQL",
    [
      [{ database: "wh" }, { row_count: 7 }, "wh · 7 rows"],
      [{}, { row_count: 0 }, "SQL · 0 rows"],
      [{}, undefined, "SQL"]
    ]
  ],

  // Airform / dbt tools
  [
    "test_dbt_models",
    FlaskIcon,
    "Test dbt Models",
    [
      [{ project: "p" }, { passed: 3 }, "p · 3 pass · 0 fail"],
      [{ project: "p" }, { failed: 1 }, "p · 0 pass · 1 fail"],
      [{}, undefined, "?"]
    ]
  ],
  [
    "list_dbt_nodes",
    StackIcon,
    "List dbt Nodes",
    [
      [{ project: "p" }, { count: 4 }, "p · 4 nodes"],
      [{}, undefined, "?"]
    ]
  ],
  [
    "get_dbt_lineage",
    GitBranchIcon,
    "dbt Lineage",
    [
      [{ project: "p" }, { nodes: [1, 2] }, "p · 2 nodes"],
      [{ project: "p" }, undefined, "p"]
    ]
  ],
  [
    "compile_dbt_model",
    GitBranchIcon,
    "Compile dbt Model",
    [
      [{ project: "p", model: "m" }, { models_compiled: 3 }, "p · m"],
      [{ project: "p" }, { models_compiled: 3 }, "p · 3 models"],
      [{}, undefined, "?"]
    ]
  ],
  [
    "run_dbt_models",
    DatabaseIcon,
    "Run dbt Models",
    [
      [
        { project: "p", selector: "s" },
        { results: [{ status: "SUCCESS" }, { status: "ERROR" }, { status: "SUCCESS" }, {}] },
        "p · 2 ok · 1 err"
      ],
      [{ project: "p" }, { results: [{ status: "SUCCESS" }] }, "p · 1 ok"],
      [{ project: "p", selector: "tag:x" }, { results: [] }, "p · tag:x"],
      [{}, undefined, "?"]
    ]
  ],
  [
    "analyze_dbt_project",
    ScanIcon,
    "Analyze dbt Project",
    [
      [{ project: "p" }, { models_analyzed: 5 }, "p · 5 models"],
      [{ project: "p" }, undefined, "p"]
    ]
  ],
  [
    "get_dbt_column_lineage",
    NetworkIcon,
    "Column Lineage",
    [
      [{ project: "p" }, { edges: [1, 2] }, "p · 2 edges"],
      [{}, undefined, "?"]
    ]
  ],
  [
    "parse_dbt_project",
    GitBranchIcon,
    "Parse dbt Project",
    [
      [{ project: "p" }, { models: 6 }, "p · 6 models"],
      [{ project: "p" }, { models: [1] }, "p"]
    ]
  ],
  [
    "seed_dbt_project",
    PlantIcon,
    "Seed dbt Project",
    [
      [{ project: "p" }, { seeds_loaded: 2 }, "p · 2 seeds"],
      [{}, undefined, "?"]
    ]
  ],
  [
    "debug_dbt_project",
    BugIcon,
    "Debug dbt Project",
    [
      [{ project: "p" }, undefined, "p"],
      [{ project: "p" }, { all_ok: true, issues: [1] }, "p · OK"],
      [{ project: "p" }, { issues: [1, 2] }, "p · 2 issues"],
      [{ project: "p" }, {}, "p · Issues found"]
    ]
  ],
  [
    "clean_dbt_project",
    TrashIcon,
    "Clean dbt Project",
    [
      [{ project: "p" }, { cleaned: ["a", "b"] }, "p · 2 removed"],
      [{}, undefined, "?"]
    ]
  ],
  [
    "docs_generate_dbt",
    BookOpenIcon,
    "Generate dbt Docs",
    [
      [{ project: "p" }, { nodes: 9 }, "p · 9 nodes"],
      [{ project: "p" }, undefined, "p"]
    ]
  ],
  [
    "format_dbt_sql",
    TextAlignLeftIcon,
    "Format dbt SQL",
    [
      [{ project: "p", check: true }, { files_changed: 2 }, "p · 2 changed"],
      [{ project: "p", check: true }, undefined, "p · check"],
      [{}, undefined, "? · format"]
    ]
  ],
  [
    "manage_directory",
    FolderPlusIcon,
    "Manage Directory",
    [
      [DIR, undefined, "create · d"],
      [DIR, { status: "awaiting_response", answer: "accept" }, "create · d"],
      [DIR, { answer: "Accepted" }, "create · d · done"],
      [DIR, { answer: "REJECT" }, "create · d · rejected"],
      [{}, { answer: "maybe" }, "? · ?"]
    ]
  ],

  // Metric-tree tools
  [
    "explain_metric",
    GitBranchIcon,
    "Explain Metric",
    [
      [
        { target: "rev", current_period_end: "2026-02", previous_period_end: "2026-01" },
        undefined,
        "rev · 2026-01 → 2026-02"
      ],
      [{ target: "rev", current_period_end: "2026-02" }, undefined, "rev"],
      [{}, undefined, "?"]
    ]
  ],
  [
    "find_opportunities",
    ScanIcon,
    "Find Opportunities",
    [
      [{ target: "rev" }, { dimensions: [1, 2] }, "rev · 2 dimension(s)"],
      [{}, undefined, "?"]
    ]
  ],
  [
    "metric_sensitivity",
    NetworkIcon,
    "Metric Sensitivity",
    [
      [{ target: "rev" }, { drivers: [1] }, "rev · 1 driver(s)"],
      [{ target: "rev" }, undefined, "rev"]
    ]
  ],
  [
    "predict_impact",
    LightningIcon,
    "Predict Impact",
    [
      [
        { changes: [{ measure: "m" }, { measure: "x" }, {}] },
        { impacts: [1] },
        "m +2 more · 1 impact(s)"
      ],
      [{ changes: [{ measure: "m" }] }, undefined, "m"],
      [{}, undefined, "?"]
    ]
  ],

  // Domain event
  [
    "resolve_schema",
    StackIcon,
    "Schema",
    [
      [{}, "orders, users", "orders, users"],
      [{}, undefined, "Resolving schema…"]
    ]
  ],

  // Fallback
  [
    "custom_tool",
    WrenchIcon,
    "custom_tool",
    [
      ['{ "a": 1 }', undefined, '{"a":1}'],
      [{ key: LONG }, undefined, `${JSON.stringify({ key: LONG }).slice(0, 50)}…`],
      [`not json ${LONG}`, undefined, `not json ${LONG}`.slice(0, 50)]
    ]
  ]
];

const CASES = TOOLS.flatMap(([tool, Icon, label, examples]) =>
  examples.map(([input, output, preview]) => ({ tool, input, output, Icon, label, preview }))
);

describe("getToolDisplay, via an artifact row", () => {
  it.each(CASES)("$tool → $preview", ({ tool, input, output, Icon, label, preview }) => {
    const shown = display(artifact(tool, input, output));
    expect(shown.label).toBe(label);
    expect(shown.preview).toBe(preview);
    expect(shown.icon).toBe(iconShape(Icon));
    expect(shown.isError).toBe(false);
  });

  it("marks a finished init_dbt_project that did not succeed as an error", () => {
    const shown = display(artifact("init_dbt_project", { name: "n" }, { ok: false }));
    expect(shown).toMatchObject({
      label: "Init dbt Project",
      preview: "n",
      isError: true,
      icon: iconShape(FolderPlusIcon)
    });
  });

  it.each([
    ["no output", undefined, "n"],
    ["pending", { status: "awaiting_response", ok: false }, "n"],
    ["created", { ok: true }, "n · created"]
  ])("does not mark init_dbt_project %s as an error", (_name, output, preview) => {
    const shown = display(artifact("init_dbt_project", { name: "n" }, output));
    expect(shown).toMatchObject({
      label: "Init dbt Project",
      preview,
      isError: false,
      icon: iconShape(FolderPlusIcon)
    });
  });

  it("names an unnamed init_dbt_project ?", () => {
    expect(display(artifact("init_dbt_project", {})).preview).toBe("?");
  });

  it("ignores the item's own isError flag", () => {
    const shown = display(artifact("search", { pattern: "x" }, undefined, { isError: true }));
    expect(shown.isError).toBe(false);
  });
});

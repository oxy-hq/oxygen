// ── Onboarding State Machine Types ──────────────────────────────────────────

export type OnboardingStep =
  | "welcome"
  | "llm_provider"
  | "llm_model"
  | "llm_key"
  | "warehouse_type"
  | "warehouse_credentials"
  | "connection_test"
  | "schema_discovery"
  | "table_selection"
  | "building" // Phase 2: hands off to real builder agent
  // GitHub-import flow: we already have the repo's config.yml, so the user
  // only needs to fill in the secrets referenced there (not pick a
  // provider / warehouse type). Each of these steps runs once per missing
  // entry — state tracks a cursor into the list.
  | "github_loading"
  | "github_llm_keys"
  | "github_warehouse_creds"
  | "github_connection_test"
  | "complete";

/**
 * Onboarding flow variant.
 *
 * - `"new"`: blank workspace — full provider / model / table selection /
 *   agentic build.
 * - `"github"`: cloned Oxy repo with existing agents + apps + semantic model —
 *   collects only the secrets the repo's `config.yml` references and validates
 *   warehouse connectivity.
 * - `"demo"`: pre-seeded sample workspace — same shape as `"github"` (everything
 *   is already built, we just need an LLM key), but always uses DuckDB so
 *   warehouse credentials don't need to be collected.
 */
export type OnboardingMode = "new" | "github" | "demo";

/** Description of a single LLM API key the repo's config.yml references. */
interface GithubSetupKeyVar {
  var_name: string;
  vendor: string;
  sample_model_name?: string;
}

/** A `*_var` secret on a warehouse that hasn't been provided yet. */
interface GithubSetupMissingVar {
  field: string;
  var_name: string;
  /** True when there's no inline plaintext in config.yml — user must fill in. */
  required: boolean;
}

/** A warehouse declared in config.yml with missing credential secrets. */
interface GithubSetupWarehouse {
  name: string;
  dialect: string;
  missing_vars: GithubSetupMissingVar[];
}

/**
 * Result of inspecting the imported repo's `config.yml` for secrets that
 * still need to be provided before the user can query the workspace.
 */
interface GithubSetup {
  missing_llm_key_vars: GithubSetupKeyVar[];
  warehouses: GithubSetupWarehouse[];
}

type LlmProvider = "anthropic" | "openai";
type WarehouseType = "bigquery" | "snowflake" | "clickhouse" | "duckdb";

type ConnectionStatus = "idle" | "testing" | "success" | "failed";

type BuildPhase = "semantic_layer" | "config" | "agent";
type PhaseStatus = "running" | "done" | "failed";

interface SchemaInfo {
  schema: string;
  /**
   * Tables discovered so far. Empty until the user expands the schema in the
   * picker or until the filtered re-sync hydrates them for the selected
   * tables. Use `tableCount` instead of `tables.length` for the total.
   */
  tables: TableInfo[];
  /** Total tables in this schema reported by the warehouse at discovery. */
  tableCount: number;
  /** Has the per-schema `inspectSchemaTables` call populated `tables`? */
  loaded: boolean;
  /** True while the per-schema fetch is in flight. */
  loading?: boolean;
  /** Error message from the most recent per-schema fetch. */
  loadError?: string;
}

interface TableInfo {
  name: string;
  /** Per-column metadata, hydrated only after a filtered re-sync. */
  columns: ColumnInfo[];
  /** Total column count reported at discovery, shown in the picker badge. */
  columnCount?: number;
  rowCount?: number;
}

interface ColumnInfo {
  name: string;
  type: string;
}

export interface OnboardingState {
  step: OnboardingStep;
  /** Matches `Workspace.storage_key`. Used as both the localStorage namespace
   * and a hydration guard — a persisted blob whose `storageKey` doesn't match
   * the active workspace is discarded rather than re-hydrating into it. */
  storageKey?: string;
  /** Which onboarding variant this run is. Defaults to `"new"`. */
  mode?: OnboardingMode;
  /** For `mode === "github"`: the setup work detected from the cloned repo. */
  githubSetup?: GithubSetup;
  /** For `mode === "github"`: cursor into `githubSetup.missing_llm_key_vars`. */
  githubLlmKeyCursor?: number;
  /**
   * For `mode === "github"`: true while the active LLM key is being verified
   * against the provider. Disables the input + flips the button label so the
   * user can't double-submit while a probe is in flight.
   */
  githubLlmKeyTesting?: boolean;
  /**
   * For `mode === "github"`: error from the most recent LLM key validation
   * attempt for the active cursor entry. Cleared on advance / re-submit.
   */
  githubLlmKeyError?: string;
  /** For `mode === "github"`: cursor into `githubSetup.warehouses`. */
  githubWarehouseCursor?: number;
  /**
   * For `mode === "github"`: per-warehouse connection-test results. Populated
   * as each warehouse test completes; used so the completion screen can show
   * which warehouses the user skipped.
   */
  githubWarehouseResults?: Record<string, "success" | "skipped" | "failed">;
  /**
   * For `mode === "github"`: true while the active warehouse's Save & Test
   * submission is in flight (saving secrets + exercising the connection).
   * Used to disable the form and surface a "Testing connection…" label.
   */
  githubWarehouseSubmitting?: boolean;
  /**
   * For `mode === "github"`: connection-test error for the active warehouse.
   * Shown inline under the form so the user can correct typos and retry;
   * cleared when they resubmit or advance past this warehouse.
   */
  githubWarehouseError?: string;
  llmProvider?: LlmProvider;
  llmApiKey?: string;
  /**
   * True while the API key submitted on the `llm_key` step is being verified
   * against the provider. The submit button stays disabled and the spinner
   * label is shown until verification settles.
   */
  llmKeyTesting?: boolean;
  /**
   * Error from the most recent LLM key validation attempt. Cleared when the
   * user re-submits or navigates away from the step. Surfacing the failure
   * inline keeps the user on the same step instead of advancing into a
   * doomed warehouse-setup flow.
   */
  llmKeyError?: string;
  llmModel?: string; // config name (e.g., "claude-sonnet-4-6")
  llmModelRef?: string; // provider model ID (e.g., "claude-sonnet-4-6")
  llmVendor?: string; // vendor name for config.yml (e.g., "anthropic")
  warehouseType?: WarehouseType;
  warehouseCredentials?: Record<string, string>;
  /**
   * For the DuckDB "upload files" path: relative paths (inside workspace root)
   * of CSV / Parquet files that onboarding uploaded for the user. Empty / unset
   * means the user chose the classic "point at an existing directory" fallback.
   */
  uploadedWarehouseFiles?: string[];
  /**
   * Subdir (relative to workspace root) the uploaded files were written to.
   * Set in tandem with `uploadedWarehouseFiles`; used as `file_search_path` in
   * the generated DuckDB warehouse config and as the directory to recursively
   * delete on "Start over".
   */
  uploadedWarehouseSubdir?: string;
  connectionStatus: ConnectionStatus;
  connectionError?: string;
  discoveredSchemas: SchemaInfo[];
  schemaDiscoveryError?: string;
  /**
   * Live status text streamed from the schema-inspect SSE while the discovery
   * step is in flight. Cleared once `discoveredSchemas` is populated. Used to
   * keep the user informed during long Snowflake / BigQuery inspections.
   */
  schemaDiscoveryStatus?: string;
  selectedTables: string[]; // "schema.table" format
  /** Thread ID shared across all build phases (created on first phase). */
  builderThreadId?: string;
  /** Per-phase run IDs, set when each phase starts. */
  phaseRunIds?: Partial<Record<BuildPhase, string>>;
  /** Per-phase status, updated as runs complete. */
  phaseStatuses?: Partial<Record<BuildPhase, PhaseStatus>>;
  /** Per-table view run IDs (parallel semantic view creation). */
  viewRunIds?: Record<string, string>;
  /** Per-table view run statuses. */
  viewRunStatuses?: Record<string, PhaseStatus>;
  buildError?: string;
  /** File paths created during the build (persisted for reload). */
  createdFiles?: string[];
  /** Sample questions extracted from the app builder output (persisted for reload). */
  sampleQuestions?: string[];
}

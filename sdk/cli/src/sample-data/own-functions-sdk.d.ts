/**
 * More of `@oxy-hq/sdk/testing`, as `types/sdk-testing.d.ts` declares its first
 * slice and for the reason it gives: what it takes to run an app's functions on
 * made-up data. The bundle and the tests run the real module, so a name or a
 * shape that drifted fails in `own-functions.test.ts`.
 */
declare module "@oxy-hq/sdk/testing" {
  /** A file in the app's store. */
  export interface StoredObject {
    key: string;
    /** Base64. */
    body: string;
    contentType: string | null;
    size: number;
    lastModified: string;
  }

  export interface RefusalTemplate {
    readonly refusal: string;
  }

  /** What the platform says when it refuses, with `{placeholder}`s. */
  export const REFUSALS: Readonly<
    Record<
      | "airhouse"
      | "databaseNotConfigured"
      | "oltp"
      | "oltpParamsNotArray"
      | "oltpUnsupportedColumn"
      | "slugCannotBackASchema",
      RefusalTemplate
    >
  >;

  /** What the platform puts before a refusal: `ctx.oltp`, `ctx.tx`. */
  export const SURFACES: Readonly<
    Record<
      "airhouse" | "fetch" | "llm" | "oltp" | "query" | "semanticQuery" | "tx" | "warehouse",
      string
    >
  >;

  export function hostError(surface: string, message: string): Error;
  export function refuse(
    surface: string,
    template: RefusalTemplate,
    vars?: Record<string, string | number>
  ): Error;

  /** `btoa` and `atob` as a function has them. */
  export function isolateBtoa(input: unknown): string;
  export function isolateAtob(input: unknown): string;

  /** The Postgres schema an app's slug gives it; `null` when it gives none. */
  export function writerSchema(slug: string): string | null;

  export interface TestContextOptions {
    user?: Record<string, unknown>;
    llm?: (request: unknown) => Promise<unknown>;
  }

  interface OrgPerson {
    id: string;
    name: string;
    role: string | null;
    kind: "member" | "frontline";
  }

  export interface TestContext {
    /** What the manifest lets the function do. */
    readonly gates: { oltp: boolean; airhouse: boolean; writerSchema: string | null };
    readonly state: {
      readonly org: { people: OrgPerson[]; places: object[]; assignments: object[] };
      readonly storage: Map<string, StoredObject>;
      readonly fetch: { on(url: RegExp, answer: (url: string) => unknown): void };
      /** Tables in memory that statements are run on. */
      readonly airhouse: object;
      warehouse(database: string): object;
    };
  }
}

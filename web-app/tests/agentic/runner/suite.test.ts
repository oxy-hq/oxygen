import { existsSync, readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { parse } from "yaml";
import { loadFlow } from "./yaml-loader";

/**
 * The suite's own shape, checked for free.
 *
 * Everything here is a mistake that costs a CI run to find and says nothing
 * about the product when it does. None of it needs a browser, a backend or an
 * API key, so it runs in the same second as the rest of `vitest`.
 *
 * The one that prompted the file: the CI matrix in
 * `web-app/tests/agentic/ci-buckets.json` (until 2026-12-02 an inline JSON
 * string in `.github/workflows/agentic-tests.yaml`) names flows by FILENAME,
 * and the runner selects a flow whose filename merely CONTAINS a
 * positional argument. So a renamed flow leaves a bucket matching nothing, and
 * a bucket that matches nothing is not an error — it is a green job that ran no
 * test. Recentring the matrix on the custom-app and pipeline buckets rewrote
 * every one of those names at once, which is exactly when a typo gets in.
 */

const FLOWS_DIR = resolve(__dirname, "../flows");
// The file CI reads: `ci.yaml`'s `changesets` job and agentic-tests.yaml's
// `resolve-matrix` both load it, so the test reads it too, not a copy.
const BUCKETS = resolve(__dirname, "../ci-buckets.json");
// Its `OXY_DEV_LOGIN_EMAILS` is the only allow-list a CI server honours.
const WORKFLOW = resolve(__dirname, "../../../../.github/workflows/agentic-tests.yaml");

const flowFiles = (): string[] =>
  readdirSync(FLOWS_DIR)
    .filter((f) => f.endsWith(".flow.test.yml"))
    .sort();

const stem = (file: string) => file.replace(/\.flow\.test\.yml$/, "");

interface BudgetEntry {
  flow: string;
  cold_usd?: number;
  warm_usd?: number;
}

const budgets = (): BudgetEntry[] =>
  parse(readFileSync(resolve(FLOWS_DIR, "_budgets.yml"), "utf-8")) as BudgetEntry[];

/** The bucket matrix, as `ci-buckets.json` holds it. */
interface Bucket {
  name: string;
  flows: string;
  mode: string;
  seed_path?: string;
  seed_flags?: string;
  identity?: string;
  /** Where the bucket's `goto:` paths land (`OXY_PATH_PREFIX`); unset = the Demo workspace. */
  path_prefix?: string;
}

/** The flow filenames one bucket names, as the workflow space-separates them. */
const bucketFlows = (bucket: Bucket): string[] => bucket.flows.split(/\s+/).filter(Boolean);

const flowMode = (file: string) => loadFlow(resolve(FLOWS_DIR, file)).settings.backend_mode;

function buckets(): Bucket[] {
  const list = JSON.parse(readFileSync(BUCKETS, "utf-8")) as Bucket[];
  if (!Array.isArray(list) || list.length === 0) {
    throw new Error(`no buckets in ${BUCKETS}`);
  }
  return list;
}

/** The org slugs a flow's cases name through an `org:<slug>` tag. */
const flowOrgs = (file: string): Set<string> =>
  new Set(
    loadFlow(resolve(FLOWS_DIR, file)).cases.flatMap((c) =>
      (c.tags ?? []).filter((t) => t.startsWith("org:")).map((t) => t.slice("org:".length))
    )
  );

/** Whether a bucket lands on `/<slug>` as a member of that org (a seeded `@<slug>.test` person). */
const bucketReachesOrg = (bucket: Bucket, slug: string): boolean =>
  bucket.path_prefix === `/${slug}` && (bucket.identity ?? "").endsWith(`@${slug}.test`);

/** One line per (flow, org) pair that the flow's bucket cannot reach. */
function orgOffenders(bucket: Bucket): string[] {
  const where = `${bucket.name} (path_prefix "${bucket.path_prefix ?? ""}", identity "${bucket.identity ?? ""}")`;
  return bucketFlows(bucket).flatMap((file) =>
    [...flowOrgs(file)]
      .filter((slug) => !bucketReachesOrg(bucket, slug))
      .map((slug) => `${where} → ${file} names org ${slug}`)
  );
}

/** The emails the CI server's dev-login allows, as the workflow's `OXY_DEV_LOGIN_EMAILS` names them. */
function ciAllowList(): string[] {
  const line = /^\s*OXY_DEV_LOGIN_EMAILS:\s*(\S+)\s*$/m.exec(readFileSync(WORKFLOW, "utf-8"));
  if (!line) throw new Error("OXY_DEV_LOGIN_EMAILS not found in agentic-tests.yaml");
  return line[1].split(",");
}

describe("every committed flow", () => {
  it("loads through the runner's own loader", () => {
    const failures: string[] = [];
    for (const file of flowFiles()) {
      try {
        const flow = loadFlow(resolve(FLOWS_DIR, file));
        expect(flow.cases.length, `${file} declares no cases`).toBeGreaterThan(0);
      } catch (err) {
        failures.push(`${file}: ${err instanceof Error ? err.message : String(err)}`);
      }
    }
    expect(failures, failures.join("\n")).toEqual([]);
  });

  it("has a cost ceiling, and no ceiling names a flow that is gone", () => {
    const stems = new Set(flowFiles().map(stem));
    const budgeted = new Set(budgets().map((b) => b.flow));

    // A flow with no ceiling is a flow the reporter cannot warn about, which
    // is how a cost regression ships unnoticed.
    expect([...stems].filter((s) => !budgeted.has(s))).toEqual([]);
    // An orphan ceiling is a flow someone deleted and a line nobody did.
    expect([...budgeted].filter((b) => !stems.has(b))).toEqual([]);
  });

  it("states both a cold and a warm ceiling in every entry", () => {
    const partial = budgets()
      .filter((b) => typeof b.cold_usd !== "number" || typeof b.warm_usd !== "number")
      .map((b) => b.flow);
    expect(partial).toEqual([]);
  });
});

describe("the CI bucket matrix", () => {
  it("names only flows that exist", () => {
    const present = new Set(flowFiles());
    const missing = buckets().flatMap((bucket) =>
      bucketFlows(bucket)
        .filter((file) => !present.has(file))
        .map((file) => `${bucket.name} → ${file}`)
    );
    expect(missing, `bucket entries matching no flow file:\n${missing.join("\n")}`).toEqual([]);
  });

  it("names each flow in at most one bucket", () => {
    const seen = new Map<string, string>();
    const twice: string[] = [];
    for (const bucket of buckets()) {
      for (const file of bucketFlows(bucket)) {
        const first = seen.get(file);
        if (first) twice.push(`${file}: ${first} and ${bucket.name}`);
        else seen.set(file, bucket.name);
      }
    }
    expect(twice, twice.join("\n")).toEqual([]);
  });

  it("keeps every bucket on one backend mode, as the runner requires", () => {
    // Two ways to get this wrong, and the same list reports both: `pnpm
    // test:agentic` errors loudly on a mixed-mode invocation, so a bucket that
    // mixes them cannot run at all — and a bucket whose declared mode is not
    // its flows' mode boots the wrong backend for them.
    const wrong = buckets().flatMap((bucket) => {
      const modes = [...new Set(bucketFlows(bucket).map(flowMode))];
      return [
        ...(modes.length > 1 ? [`${bucket.name} mixes modes: ${modes.join(" + ")}`] : []),
        ...modes
          .filter((mode) => mode !== bucket.mode)
          .map((mode) => `${bucket.name} declares ${bucket.mode}, flow is ${mode}`)
      ];
    });
    expect(wrong, wrong.join("\n")).toEqual([]);
  });

  it("gives every bucket a seed path that exists and an identity to sign in as", () => {
    const repo = resolve(__dirname, "../../../..");
    const wrong: string[] = [];
    for (const bucket of buckets()) {
      if (!bucket.identity) wrong.push(`${bucket.name}: no identity`);
      if (!bucket.seed_path) wrong.push(`${bucket.name}: no seed_path`);
      else if (!existsSync(resolve(repo, bucket.seed_path))) {
        wrong.push(`${bucket.name}: seed_path ${bucket.seed_path} is not in the repo`);
      }
    }
    expect(wrong, wrong.join("\n")).toEqual([]);
  });

  it("keeps warehouse-querying flows out of a fixture with no warehouse", () => {
    // The finding this test exists for, because the seed does NOT fail on it.
    // `examples/config.yml` declares `local` as `type: airhouse_managed`, and
    // the agentic job runs no Airhouse — `provision_tenants` prints
    // "skipping Airhouse tenants — no Airhouse", returns false, and the seed
    // step stays GREEN with no data loaded. A flow that then executes a query
    // fails on an empty warehouse, looking exactly like a product bug.
    // `demo_project/config.yml`'s `local` is `type: duckdb, dataset: .db/`, a
    // file in the checkout, so that fixture can answer a query.
    //
    // A case that runs a query carries the `warehouse-query` tag. Any bucket
    // on a fixture whose `local` is not file-backed may not name such a flow.
    const FILE_BACKED = new Set(["demo_project"]);
    const offenders = buckets()
      .filter((bucket) => !FILE_BACKED.has(bucket.seed_path ?? ""))
      .flatMap((bucket) =>
        bucketFlows(bucket)
          .filter((file) =>
            loadFlow(resolve(FLOWS_DIR, file)).cases.some((c) =>
              (c.tags ?? []).includes("warehouse-query")
            )
          )
          .map((file) => `${bucket.name} (seeds ${bucket.seed_path}) → ${file}`)
      );
    expect(
      offenders,
      `these flows execute a query but their bucket's fixture has no warehouse:\n${offenders.join("\n")}`
    ).toEqual([]);
  });

  it("keeps a flow that needs the fixture app in a bucket that seeds it", () => {
    // `--fixtures` builds the `local/pulse-demo` app (releases, invocations, audit rows). A case
    // tagged `needs-fixtures` asserts on it, so its bucket's `seed_flags` must carry the flag:
    // otherwise the flow fails on a page with nothing on it, which reads as a product bug.
    const offenders = buckets()
      .filter((bucket) => !(bucket.seed_flags ?? "").split(/\s+/).includes("--fixtures"))
      .flatMap((bucket) =>
        bucketFlows(bucket)
          .filter((file) =>
            loadFlow(resolve(FLOWS_DIR, file)).cases.some((c) =>
              (c.tags ?? []).includes("needs-fixtures")
            )
          )
          .map((file) => `${bucket.name} (seed_flags "${bucket.seed_flags ?? ""}") → ${file}`)
      );
    expect(
      offenders,
      `these flows need the fixture app but their bucket does not seed with --fixtures:\n${offenders.join("\n")}`
    ).toEqual([]);
  });

  it("signs every bucket in as an identity the CI server's dev-login allows", () => {
    // A bucket identity missing from `OXY_DEV_LOGIN_EMAILS` gets a 403 from dev-login and fails
    // before its first locator, which reads like a broken page.
    const allowed = ciAllowList();
    const offenders = buckets()
      .filter((bucket) => bucket.identity && !allowed.includes(bucket.identity))
      .map((bucket) => `${bucket.name}: ${bucket.identity}`);
    expect(
      offenders,
      `identities missing from OXY_DEV_LOGIN_EMAILS:\n${offenders.join("\n")}`
    ).toEqual([]);
  });

  it("keeps a flow that names an org in a bucket whose identity can reach that org", () => {
    // A case tagged `org:<slug>` drives that org's own pages. Only a bucket whose `path_prefix`
    // is `/<slug>` and whose identity is a member of the org (a seeded `@<slug>.test` person)
    // lands there; anywhere else the flow opens the Demo workspace, or a 404.
    const offenders = buckets().flatMap(orgOffenders);
    expect(
      offenders,
      `flows outside a bucket that reaches their org:\n${offenders.join("\n")}`
    ).toEqual([]);
  });

  it("only gives a bucket a path_prefix when its identity belongs to that org", () => {
    const offenders = buckets()
      .filter((b) => b.path_prefix)
      .filter((b) => !(b.identity ?? "").endsWith(`@${b.path_prefix?.replace(/^\//, "")}.test`))
      .map((b) => `${b.name}: ${b.path_prefix} with ${b.identity}`);
    expect(offenders, `a path_prefix the identity cannot reach:\n${offenders.join("\n")}`).toEqual(
      []
    );
  });

  it("covers the product's core surfaces", () => {
    // The claim this recentring exists to make, kept honest: whatever the
    // buckets are called, the matrix has to run at least one flow about the
    // served custom app, one about its console, and one about the pipeline.
    // Until 2026-11-26 it ran none of the three.
    const inCi = buckets().flatMap(bucketFlows);
    const targets = new Set(inCi.map((f) => loadFlow(resolve(FLOWS_DIR, f)).target));
    expect(
      targets.has("custom-app"),
      `no custom-app flow in CI; buckets run ${inCi.join(" ")}`
    ).toBe(true);
    expect(targets.has("pipeline"), `no pipeline flow in CI; buckets run ${inCi.join(" ")}`).toBe(
      true
    );
  });
});

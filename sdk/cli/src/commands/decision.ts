/**
 * `oxyc decision` — publish and promote a decision's module.
 *
 * A decision belongs to no app: its module is built and published on its own,
 * and apps list the decisions they use in oxy-app.json (`decisions`). Each verb
 * is a thin client over one route:
 *
 *   publish <file.decision.yml>   POST /api/projects/{workspace}/decisions/{name}/builds
 *   promote <name> [--build id]   POST /api/projects/{workspace}/decisions/{name}/promote
 *   builds <name>                 GET  /api/projects/{workspace}/decisions/{name}/builds
 *
 * `publish` bundles the file's `module:` (relative to the file) with esbuild,
 * hashes the `.decision.yml` it was built against, and uploads both; the build
 * lands on the decision's staging. A run refuses a build whose file hash is not
 * the compiled file's, so publish after the file you built against has compiled.
 */

import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { parse as parseYaml } from "yaml";
import { substitutePlaceholders } from "../api/paths.js";
import type { Context } from "../context/resolve.js";
import { bundleDecisionModule, type Runner } from "../publish/functions.js";
import { captureGitSource } from "../publish/provenance.js";
import * as log from "../ui/log.js";
import { usageError } from "../util/errors.js";
import { call } from "./experiments-client.js";

export interface DecisionBuild {
  build_id: string;
  module_sha256: string;
  file_sha256: string;
  commit_sha: string | null;
  created_at: string;
}

interface Published {
  build: DecisionBuild;
  environment: string;
  matches_compiled: boolean;
}

interface BuildList {
  production: DecisionBuild | null;
  staging: DecisionBuild | null;
  builds: DecisionBuild[];
  compiled_file_sha256: string | null;
}

/** `/api/projects/{workspace}/decisions/<name>/<rest>`, the workspace resolved now. */
export function decisionPath(ctx: Context, name: string, rest: string): string {
  const root = substitutePlaceholders("/api/projects/{workspace}/decisions", ctx.placeholders());
  return `${root}/${encodeURIComponent(name)}/${rest}`;
}

/** The decision file's `name` and `module`, and the sha256 of its bytes. */
export function readDecisionFile(path: string): {
  name: string;
  module: string;
  fileSha256: string;
} {
  let bytes: Buffer;
  try {
    bytes = readFileSync(path);
  } catch (cause) {
    throw usageError(`cannot read ${path}: ${(cause as Error).message}`);
  }
  let doc: unknown;
  try {
    doc = parseYaml(bytes.toString("utf8"));
  } catch (cause) {
    throw usageError(`${path} is not YAML: ${(cause as Error).message}`);
  }
  const { name, module } = (doc ?? {}) as { name?: unknown; module?: unknown };
  if (typeof name !== "string" || !name) throw usageError(`${path} has no \`name:\``);
  if (typeof module !== "string" || !module) {
    throw usageError(
      `${path} has no \`module:\``,
      "name the decision's TypeScript module, relative to the file: `module: restock.decision.ts`"
    );
  }
  return { name, module, fileSha256: createHash("sha256").update(bytes).digest("hex") };
}

const short = (sha: string | null | undefined): string => (sha ? sha.slice(0, 12) : "—");

export async function runDecisionPublish(
  ctx: Context,
  file: string,
  opts: { buildId?: string; json?: boolean; run?: Runner }
): Promise<void> {
  const path = resolve(ctx.cwd, file);
  const { name, module, fileSha256 } = readDecisionFile(path);
  const dir = dirname(path);
  const out = mkdtempSync(join(tmpdir(), "oxyc-decision-"));
  try {
    const outfile = join(out, "decision.js");
    bundleDecisionModule(relative(dir, resolve(dir, module)), outfile, dir, opts.run);
    const source = readFileSync(outfile, "utf8");
    const published = await call<Published>(ctx, "POST", decisionPath(ctx, name, "builds"), {
      v: 1,
      module: source,
      file_sha256: fileSha256,
      commit_sha: captureGitSource(dir).commit,
      build_id: opts.buildId
    });
    if (opts.json) {
      process.stdout.write(`${JSON.stringify(published, null, 2)}\n`);
      return;
    }
    log.info(
      `published ${name} build ${published.build.build_id} to ${published.environment} (module ${short(published.build.module_sha256)}, file ${short(fileSha256)})`
    );
    if (!published.matches_compiled) {
      log.warn(
        `the workspace has not compiled this version of ${relative(ctx.cwd, path)} yet: a run refuses the build until it has — push it, wait for the compile, then run`
      );
    }
    log.info(`promote it to production with \`oxyc decision promote ${name}\``);
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
}

export async function runDecisionPromote(
  ctx: Context,
  name: string,
  opts: { build?: string; json?: boolean }
): Promise<void> {
  const body = opts.build ? { v: 1, build_id: opts.build } : { v: 1 };
  const result = await call<{ build: DecisionBuild }>(
    ctx,
    "POST",
    decisionPath(ctx, name, "promote"),
    body
  );
  if (opts.json) {
    process.stdout.write(`${JSON.stringify(result, null, 2)}\n`);
    return;
  }
  log.info(`${name} production now serves build ${result.build.build_id}`);
}

export async function runDecisionBuilds(
  ctx: Context,
  name: string,
  opts: { json?: boolean }
): Promise<void> {
  const list = await call<BuildList>(ctx, "GET", decisionPath(ctx, name, "builds"));
  if (opts.json) {
    process.stdout.write(`${JSON.stringify(list, null, 2)}\n`);
    return;
  }
  const mark = (b: DecisionBuild): string =>
    [
      list.production?.build_id === b.build_id ? "production" : "",
      list.staging?.build_id === b.build_id ? "staging" : ""
    ]
      .filter(Boolean)
      .join(", ");
  const stale = (b: DecisionBuild): string =>
    list.compiled_file_sha256 && b.file_sha256 !== list.compiled_file_sha256
      ? "  (built from another version of the file)"
      : "";
  if (list.builds.length === 0) {
    process.stdout.write(`${name} has no builds: \`oxyc decision publish <file>\`\n`);
    return;
  }
  for (const b of list.builds) {
    const where = mark(b);
    process.stdout.write(
      `${b.build_id}  ${b.created_at}  file ${short(b.file_sha256)}${where ? `  [${where}]` : ""}${stale(b)}\n`
    );
  }
}

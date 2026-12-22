/**
 * `oxyc airdynamic` — publish and promote a world's module.
 *
 *   publish <file.dynamic.yml>   POST /api/{workspace}/airdynamic/worlds/{world}/builds
 *   promote <world> [--build]    POST /api/{workspace}/airdynamic/worlds/{world}/promote
 *   builds <world>               GET  /api/{workspace}/airdynamic/worlds/{world}/builds
 *
 * `publish` bundles the file's `module:` (relative to the file) with esbuild and
 * uploads it with the file's text. Staging serves the build once its replay gate
 * passes; production only serves a build the gate passed (`409 build_not_served`)
 * and whose world file is the compiled one (`409 build_mismatch`).
 */

import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { parse as parseYaml } from "yaml";
import { substitutePlaceholders } from "../api/paths.js";
import { parseJson } from "../api/request.js";
import type { Context } from "../context/resolve.js";
import { bundleDecisionModule, type Runner } from "../publish/functions.js";
import { captureGitSource } from "../publish/provenance.js";
import * as log from "../ui/log.js";
import { CliError, ExitCode, usageError } from "../util/errors.js";
import { call, experimentError, send } from "./experiments-client.js";

export interface GateFailure {
  export: string;
  why: string;
}

export interface GateReport {
  passed: boolean;
  /** UTC microseconds since the Unix epoch. */
  at: number;
  steps: [number, number];
  rows: number;
  failures: GateFailure[];
}

export interface WorldBuild {
  build: string;
  schema_hash: string;
  commit_sha: string | null;
  created_by: string | null;
  created_at: string;
  gate: GateReport | null;
  environments: string[];
}

interface Published {
  build: string;
  schema_hash: string;
  matches_compiled: boolean;
}

/** `/api/{workspace}/airdynamic/worlds/<world>/<rest>`, the workspace resolved now. */
export function worldPath(ctx: Context, world: string, rest: string): string {
  const root = substitutePlaceholders("/api/{workspace}/airdynamic/worlds", ctx.placeholders());
  return `${root}/${encodeURIComponent(world)}/${rest}`;
}

/** The world file's `name` and `module`, and its text. A world with no module is refused. */
export function readWorldFile(path: string): { name: string; module: string; text: string } {
  let text: string;
  try {
    text = readFileSync(path, "utf8");
  } catch (cause) {
    throw usageError(`cannot read ${path}: ${(cause as Error).message}`);
  }
  let doc: unknown;
  try {
    doc = parseYaml(text);
  } catch (cause) {
    throw usageError(`${path} is not YAML: ${(cause as Error).message}`);
  }
  const { name, module, observe } = (doc ?? {}) as {
    name?: unknown;
    module?: unknown;
    observe?: unknown;
  };
  if (observe === "exact") {
    throw usageError(
      "this world has no module to publish",
      "`observe: exact` worlds are scored by the built-in observer; pushing the file is enough"
    );
  }
  if (typeof name !== "string" || !name) throw usageError(`${path} has no \`name:\``);
  if (typeof module !== "string" || !module) {
    throw usageError(
      `${path} has no \`module:\``,
      "name the world's TypeScript module, relative to the file: `module: forecast.world.ts`"
    );
  }
  return { name, module, text };
}

export async function runAirdynamicPublish(
  ctx: Context,
  file: string,
  opts: { json?: boolean; run?: Runner }
): Promise<void> {
  const path = resolve(ctx.cwd, file);
  const { name, module, text } = readWorldFile(path);
  const dir = dirname(path);
  const out = mkdtempSync(join(tmpdir(), "oxyc-airdynamic-"));
  try {
    const outfile = join(out, "world.js");
    // An absolute entry: `pnpm exec` runs esbuild at the package root, not in `dir`,
    // so a path relative to the world file would not resolve from a subfolder.
    bundleDecisionModule(resolve(dir, module), outfile, dir, opts.run, "airdynamic");
    const published = await call<Published>(ctx, "POST", worldPath(ctx, name, "builds"), {
      v: 1,
      world_file: text,
      module: readFileSync(outfile, "utf8"),
      commit_sha: captureGitSource(dir).commit
    });
    if (opts.json) {
      process.stdout.write(`${JSON.stringify(published, null, 2)}\n`);
      return;
    }
    log.info(
      `published ${name} build ${published.build} (schema ${published.schema_hash.slice(0, 12)})`
    );
    log.info(`matches_compiled: ${published.matches_compiled}`);
    if (!published.matches_compiled) {
      log.warn(
        `the workspace has not compiled this version of ${relative(ctx.cwd, path)}, so the gate fails this build: push the file, wait for its compile, then publish again`
      );
    }
    log.info(`the gate runs now: \`oxyc airdynamic builds ${name}\``);
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
}

/** The gate's failures, one line each, for a 409 body. */
function gateLines(gate: GateReport | null | undefined): string[] {
  if (!gate) return ["the gate has not run yet"];
  const lines = [`gate ${gate.passed ? "passed" : "failed"}: ${gate.failures.length} failure(s)`];
  for (const f of gate.failures) lines.push(`  ${f.export}: ${f.why}`);
  return lines;
}

export async function runAirdynamicPromote(
  ctx: Context,
  world: string,
  opts: { build?: string; json?: boolean }
): Promise<void> {
  const path = worldPath(ctx, world, "promote");
  const response = await send(
    ctx,
    "POST",
    path,
    opts.build ? { v: 1, build: opts.build } : { v: 1 }
  );
  if (response.status === 409) throw promoteConflict(world, response.body);
  if (response.status < 200 || response.status >= 300) {
    throw experimentError("POST", path, response);
  }
  const result = parseJson(response.body) as { build?: string; environment?: string } | null;
  if (!result?.build) {
    throw new CliError(`POST ${path} answered without a build`, { code: ExitCode.FAILURE });
  }
  if (opts.json) {
    process.stdout.write(`${JSON.stringify(result, null, 2)}\n`);
    return;
  }
  log.info(`${world} ${result.environment} now serves build ${result.build}`);
}

/** A refused promote: the gate has not passed (with its failures), or the build is of another world file. */
function promoteConflict(world: string, raw: string): CliError {
  const body = (parseJson(raw) ?? {}) as {
    error?: string;
    message?: string;
    hint?: string;
    gate?: GateReport | null;
  };
  const builds = `oxyc airdynamic builds ${world}`;
  if (body.error === "build_mismatch") {
    return new CliError(
      body.message ?? "this build was made for another version of the world file",
      {
        code: ExitCode.REQUEST,
        remedy: body.hint ?? `push the world file, then publish again (${builds})`,
        serverCode: "build_mismatch"
      }
    );
  }
  return new CliError(body.message ?? "production serves only a build whose gate passed", {
    code: ExitCode.REQUEST,
    detail: gateLines(body.gate).join("\n"),
    remedy: body.hint ?? `check \`${builds}\`; publish again if the build stays pending`,
    serverCode: "build_not_served"
  });
}

/** passed / failed: n / pending. */
export function gateCell(gate: GateReport | null): string {
  if (!gate) return "pending";
  return gate.passed ? "passed" : `failed: ${gate.failures.length}`;
}

export async function runAirdynamicBuilds(
  ctx: Context,
  world: string,
  opts: { json?: boolean }
): Promise<void> {
  const builds = await call<WorldBuild[]>(ctx, "GET", worldPath(ctx, world, "builds"));
  if (opts.json) {
    process.stdout.write(`${JSON.stringify(builds, null, 2)}\n`);
    return;
  }
  if (builds.length === 0) {
    process.stdout.write(`${world} has no builds: \`oxyc airdynamic publish <file>\`\n`);
    return;
  }
  const rows: string[][] = [
    ["BUILD", "CREATED", "GATE", "ENVIRONMENTS"],
    ...builds.map((b) => [
      b.build,
      b.created_at,
      gateCell(b.gate),
      b.environments.join(", ") || "—"
    ])
  ];
  const widths = (rows[0] ?? []).map((_, i) => Math.max(...rows.map((r) => r[i]?.length ?? 0)));
  for (const r of rows) {
    process.stdout.write(
      `${r
        .map((c, i) => c.padEnd(widths[i] ?? 0))
        .join("  ")
        .trimEnd()}\n`
    );
  }
}

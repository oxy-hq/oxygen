/**
 * `oxyc sdk upgrade <version> [app…]`: the same SDK bump, on many apps.
 *
 * The server says which apps are live and which commit each came from; the
 * repositories say which folder and which SDK. Nobody keeps a list.
 *
 * LOCAL, AND IT STOPS THERE. Files change in clones this command made. It does
 * not commit, push or publish — the boundary `util/git.ts` states for the whole
 * tool.
 */

import { mkdirSync, writeFileSync } from "node:fs";
import { availableParallelism, homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { withGuardedBrowser } from "../checks/loads-browser.js";
import { loadChromium } from "../checks/playwright.js";
import type { Context } from "../context/resolve.js";
import { SDK_PACKAGE } from "../publish/versions.js";
import { isExactVersion } from "../sdk-upgrade/bump.js";
import { type Run, runIn, turns } from "../sdk-upgrade/exec.js";
import type { ChangedScreen, Opener } from "../sdk-upgrade/open-app.js";
import { type Place, placesIn, type Skip, type Source, sourceOf } from "../sdk-upgrade/places.js";
import { type UpgradeReport, type UpgradeStatus, upgradeRepo } from "../sdk-upgrade/upgrade.js";
import { cloneDir } from "../sdk-upgrade/work.js";
import {
  commitsBehind,
  committedFile,
  ensureClone,
  startCommit,
  workspaceAround
} from "../sdk-upgrade/workcopy.js";
import * as log from "../ui/log.js";
import { table } from "../ui/render.js";
import { out } from "../ui/tty.js";
import { CliError, ExitCode, usageError } from "../util/errors.js";
import { BUILDS_CONCURRENCY, printJson } from "./apps.js";
import {
  type AppRow,
  appLabel,
  type Conn,
  CUSTOMER_APPS,
  connect,
  fetchBuilds,
  listAllApps,
  mapBounded
} from "./apps-client.js";

export interface SdkUpgradeFlags {
  org?: string;
  skip: string[];
  dir?: string;
  jobs?: string;
  /** Open each app in a browser, with and without the upgrade. */
  open: boolean;
  dryRun: boolean;
  json: boolean;
}

/** An app whose repository could not be read at all. */
interface Unread {
  app: string;
  repo: string;
  detail: string;
}

/** What was tested: a clone is kept between runs, and may be old. */
interface Clone {
  repo: string;
  path: string;
  commit: string;
  /** `null` when GitHub could not be asked. */
  commits_behind: number | null;
}

interface Report {
  version: string;
  dir: string;
  clones: Clone[];
  upgraded: UpgradeReport[];
  skipped: Skip[];
  unread: Unread[];
}

function jobsFrom(flag: string | undefined): number {
  if (flag === undefined) return Math.min(4, Math.max(1, Math.floor(availableParallelism() / 3)));
  const jobs = Number(flag);
  if (!Number.isInteger(jobs) || jobs < 1)
    throw usageError(`--jobs ${flag} is not a number above 0`);
  return jobs;
}

/** The apps asked for, or every live one in scope. A name that matches nothing is an error. */
function choose(rows: AppRow[], asked: string[], flags: SdkUpgradeFlags): AppRow[] {
  const labels = new Set(rows.map(appLabel));
  const unknown = [...asked, ...flags.skip].filter((app) => !labels.has(app));
  if (unknown.length > 0) {
    throw new CliError(`no such app: ${unknown.join(", ")}`, {
      code: ExitCode.NOT_FOUND,
      hint: "apps are named <org-slug>/<app-slug> — `oxyc apps list` shows them"
    });
  }
  const { org } = flags;
  const outside = org ? asked.filter((app) => !app.startsWith(`${org}/`)) : [];
  if (outside.length > 0) throw usageError(`${outside.join(", ")}: not in --org ${org}`);
  if (org && !rows.some((row) => row.org_slug === org)) {
    throw new CliError(`no app you can see is in "${org}"`, { code: ExitCode.NOT_FOUND });
  }
  return rows
    .filter((row) => (asked.length > 0 ? asked.includes(appLabel(row)) : row.published_at != null))
    .filter((row) => !org || row.org_slug === org)
    .sort((a, b) => appLabel(a).localeCompare(appLabel(b)));
}

/** Which repository and commit each app is live from. */
async function findSources(
  conn: Conn,
  rows: AppRow[],
  skip: string[]
): Promise<{ sources: Source[]; skips: Skip[] }> {
  const found = await mapBounded(rows, BUILDS_CONCURRENCY, async (row): Promise<Source | Skip> => {
    if (skip.includes(appLabel(row))) {
      return { app: appLabel(row), reason: "asked_to_skip", detail: "--skip" };
    }
    return sourceOf(row, await fetchBuilds(conn, row.id));
  });
  return {
    sources: found.filter((f): f is Source => "sha" in f),
    skips: found.filter((f): f is Skip => "reason" in f)
  };
}

interface Workspace {
  dir: string;
  version: string;
  run: Run;
}

/** Clone one repository and find its folders to upgrade. */
async function openRepo(
  work: Workspace,
  repo: string,
  sources: Source[]
): Promise<{ places: Place[]; skips: Skip[]; unread: Unread[]; clone?: Clone }> {
  const root = cloneDir(work.dir, repo);
  const cloneLog = join(work.dir, "logs", repo.replace("/", "__"), "clone.log");
  const cloned = await ensureClone(work.run, repo, root, cloneLog);
  if (!cloned.ok) {
    const detail = `could not clone ${repo} — see ${cloned.log}`;
    return {
      places: [],
      skips: [],
      unread: sources.map(({ app }) => ({ app: appLabel(app), repo, detail }))
    };
  }
  const behind = await commitsBehind(root);
  if (behind === undefined) {
    log.warn(`could not ask GitHub whether ${root} is the latest ${repo}; it is used as it is`);
  } else if (behind > 0) {
    log.warn(`${root} is ${behind} commit(s) behind ${repo}; delete it to start from the latest`);
  }
  const clone = { repo, path: root, commit: startCommit(root), commits_behind: behind ?? null };
  const found = placesIn(root, sources, work.version, (path) => committedFile(root, path));
  return { ...found, unread: [], clone };
}

function byRepo(sources: Source[]): Map<string, Source[]> {
  const groups = new Map<string, Source[]>();
  for (const source of sources) {
    groups.set(source.repo, [...(groups.get(source.repo) ?? []), source]);
  }
  return groups;
}

/**
 * Refuse a version npm does not have. Every install would fail, and every app
 * would read as broken by an upgrade that does not exist. Anything but a plain
 * 404 goes on: a registry this machine reaches another way still installs.
 */
async function refuseUnpublished(version: string): Promise<void> {
  const url = `https://registry.npmjs.org/${SDK_PACKAGE.replace("/", "%2f")}/${version}`;
  const status = await fetch(url).then(
    (response) => response.status,
    () => undefined
  );
  if (status === 404) throw usageError(`${SDK_PACKAGE} ${version} is not on npm`);
}

/**
 * Start the browser once before anything is cloned. Finding out after the last
 * build that there is none would waste the run, and going on without it would
 * leave a "ready" that nobody opened. Going without it is a choice: `--no-open`.
 */
async function needBrowser(load: Opener["load"]): Promise<Opener> {
  const chromium = await load().catch(() => {
    throw new CliError("each app is opened in a browser, and Playwright is not installed", {
      code: ExitCode.USAGE,
      hint: "--no-open goes without that step",
      remedy: "npm install -g playwright && playwright install chromium"
    });
  });
  const opener = { load: async () => chromium };
  await withGuardedBrowser("http://127.0.0.1", opener, async () => undefined);
  return opener;
}

export async function runSdkUpgrade(
  ctx: Context,
  version: string,
  asked: string[],
  flags: SdkUpgradeFlags,
  load: Opener["load"] = () => loadChromium(ctx.cwd)
): Promise<void> {
  if (!isExactVersion(version)) {
    throw usageError(
      `"${version}" is not an exact version`,
      "for example: oxyc sdk upgrade 2.39.0"
    );
  }
  const turn = turns(jobsFrom(flags.jobs));
  const dir = flags.dir
    ? resolve(ctx.cwd, flags.dir)
    : join(homedir(), ".oxyc", "sdk-upgrade", version);
  const around = workspaceAround(dir);
  if (around) {
    throw usageError(
      `${dir} is inside the pnpm workspace ${around}, which pnpm would install instead`,
      "name a folder outside it with --dir"
    );
  }

  await refuseUnpublished(version);
  const opener = flags.open && !flags.dryRun ? await needBrowser(load) : undefined;
  const conn = connect(ctx);
  const { rows, complete } = await listAllApps<AppRow>(conn, CUSTOMER_APPS);
  if (!complete) log.warn(`stopped at ${rows.length} apps — the deployment has more.`);
  const { sources, skips } = await findSources(conn, choose(rows, asked, flags), flags.skip);

  const repos = byRepo(sources);
  mkdirSync(join(dir, "repos"), { recursive: true });
  log.info(`${sources.length} app(s) in ${repos.size} repositories, working in ${dir}`);

  const work = { dir, version, turn, run: runIn(turn), opener, onDone: announce };
  const opened = await Promise.all([...repos].map(([repo, group]) => openRepo(work, repo, group)));
  const report: Report = {
    version,
    dir,
    clones: opened.flatMap((o) => o.clone ?? []),
    upgraded: [],
    skipped: [...skips, ...opened.flatMap((o) => o.skips)],
    unread: opened.flatMap((o) => o.unread)
  };
  const places = opened.map((o) => o.places);
  if (flags.dryRun) {
    printPlan(report, places.flat(), flags.json);
    return;
  }

  report.upgraded = (await Promise.all(places.map((group) => upgradeRepo(work, group)))).flat();
  writeFileSync(join(dir, "report.json"), `${JSON.stringify(report, null, 2)}\n`);
  if (flags.json) printJson(report);
  else printReport(report);
  failUnlessReady(report);
}

const STATUS_TEXT: Record<UpgradeStatus, string> = {
  ready: "ready",
  ready_untested: "ready, but it has no tests",
  broken_by_upgrade: "broken by the upgrade",
  failing_before: "was failing before the upgrade",
  failed: "failed, and not known whether the upgrade did it"
};

const isReady = (report: UpgradeReport): boolean => report.status.startsWith("ready");

function announce(report: UpgradeReport): void {
  log.info(`${report.apps.join(", ")}: ${STATUS_TEXT[report.status]}`);
}

const count = (n: number, thing: string): string => `${n} ${thing}${n === 1 ? "" : "s"}`;

const screensOf = (changed: ChangedScreen[]): number => new Set(changed.map((c) => c.screen)).size;

/** What was seen of the app, and what was not: silence would read as "looked at, and fine". */
function screensDetail({ screens, steps }: UpgradeReport): string[] {
  if (!steps.some((s) => s.step === "build" && s.ok)) return [];
  if (!screens) return ["not opened"];
  const { opened, not_opened, compared, changed, unjudged } = screens;
  const parts = [`opened ${count(opened, "screen")}`];
  if (changed.length > 0) parts.push(`${screensOf(changed)} of them changed: look at the pictures`);
  if (!compared) parts.push("nothing to compare them with");
  if (unjudged.length > 0) parts.push(`${unjudged.length} could not be compared`);
  if (not_opened > 0) parts.push(`${not_opened} more not opened`);
  return parts;
}

function detailOf(report: UpgradeReport): string {
  const failed = report.steps.filter((s) => !s.ok).map((s) => s.step);
  const added = report.steps.some((s) => s.new_errors)
    ? ", with errors it did not have before"
    : "";
  const parts = failed.length > 0 ? [`${failed.join(", ")} failed${added}`] : [];
  for (const { step, failed_once } of report.steps) {
    if (failed_once) parts.push(`${step} passed only when it was run again`);
  }
  parts.push(...screensDetail(report));
  for (const { dir, version } of report.other_sdks) parts.push(`${dir} stays on SDK ${version}`);
  if (report.unreleased_files === null) parts.push("could not compare with what is live");
  else if (report.unreleased_files > 0) {
    parts.push(`also ships ${report.unreleased_files} changed file(s) that are not live yet`);
  }
  return parts.join("; ") || "—";
}

/** How many changed screens are printed for one app; the report holds them all. */
const MAX_PRINTED = 8;

/** The screens a person has to look at, with where their pictures are. */
function printChanged(report: UpgradeReport): void {
  const changed = report.screens?.changed ?? [];
  const [first] = changed;
  if (!first) return;
  const widths = new Map<string, string[]>();
  for (const { screen, viewport, diff } of changed) {
    const width = diff ? viewport : `${viewport}, only its text`;
    widths.set(screen, [...(widths.get(screen) ?? []), width]);
  }
  const lines = Array.from(widths, ([screen, at]) => `  ${screen} (${at.join("; ")})`);
  if (lines.length > MAX_PRINTED) {
    lines.splice(MAX_PRINTED, lines.length, `  and ${lines.length - MAX_PRINTED} more`);
  }
  process.stdout.write(
    `\n${out.bold(`${report.apps.join(", ")}: screens that changed`)}\n${lines.join("\n")}\n` +
      `  pictures, before and after: ${dirname(first.after)}\n`
  );
}

function printSkips(report: Report): void {
  const rows = [...report.skipped, ...report.unread];
  if (rows.length === 0) return;
  process.stdout.write(
    `\n${table(rows, [
      { header: "LEFT ALONE", value: (r) => r.app },
      { header: "WHY", value: (r) => r.detail }
    ])}\n`
  );
}

function printPlan(report: Report, places: Place[], json: boolean): void {
  if (json) {
    printJson({ ...report, upgraded: undefined, would_upgrade: places });
    return;
  }
  process.stdout.write(
    `${table(places, [
      { header: "WOULD UPGRADE", value: (p) => p.apps.join(", ") },
      { header: "SDK", value: (p) => `${p.from} → ${report.version}` },
      { header: "SOURCE", value: (p) => `${p.repo} ${p.dir}` }
    ])}\n`
  );
  printSkips(report);
}

function printReport(report: Report): void {
  process.stdout.write(
    `${table(report.upgraded, [
      { header: "APP", value: (r) => r.apps.join(", ") },
      { header: "SDK", value: (r) => `${r.from} → ${r.to}` },
      {
        header: "RESULT",
        value: (r) => (isReady(r) ? out.green : out.yellow)(STATUS_TEXT[r.status])
      },
      { header: "DETAIL", value: detailOf }
    ])}\n`
  );
  for (const app of report.upgraded.filter((r) => !isReady(r))) {
    process.stdout.write(`\n${out.bold(app.apps.join(", "))}\n  ${app.path}\n`);
    for (const step of app.steps.filter((s) => !s.ok)) {
      const before = { passes: "passes", fails: "fails too", not_run: "not run" };
      const but = step.new_errors ? ", but without these errors" : "";
      process.stdout.write(
        `  ${step.step}: failed; without the upgrade: ${before[step.before ?? "not_run"]}${but}\n`
      );
      for (const line of step.new_errors ?? step.why ?? []) process.stdout.write(`    ${line}\n`);
      process.stdout.write(`    ${step.log}\n`);
    }
  }
  for (const app of report.upgraded) printChanged(app);
  printSkips(report);
}

function failUnlessReady(report: Report): void {
  const notReady = report.upgraded.filter((r) => !isReady(r)).length;
  if (notReady + report.unread.length === 0) return;
  throw new CliError(
    `${notReady} of ${report.upgraded.length} upgraded app(s) not ready, ${report.unread.length} repository read(s) failed`,
    {
      code: ExitCode.CHECK_FAILED,
      hint: `the whole report: ${join(report.dir, "report.json")}`
    }
  );
}

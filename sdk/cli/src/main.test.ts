/**
 * The exit-code contract, exercised through the real built binary.
 *
 * Everything else in this suite tests a function. This tests the PROGRAM,
 * because the contract an agent actually depends on is "what number came back",
 * and that is decided by argument parsing, commander's exit handling and the
 * error renderer together — none of which a unit test of any one of them
 * covers. `oxyc api user --nonsense` exiting 1 instead of 2 was exactly this
 * class, and only a test at this level would have caught it.
 *
 * `pretest` builds, so `dist/` is always current here rather than whatever was
 * last built by hand.
 */

import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it, vi } from "vitest";
import { ExitCode } from "./util/errors.js";

const BIN = resolve(dirname(fileURLToPath(import.meta.url)), "..", "dist", "main.mjs");

// Every case here is a run of cold `node dist/main.mjs` starts, back to back —
// up to nineteen in one case — and each start costs ~0.2s on an idle machine
// and ~0.9s at a load of 35. Vitest's 5s default is a wall-clock budget, so the
// heaviest cases (4.2s idle) failed on a busy machine with nothing wrong.
// No assertion here measures time, only exit codes and streams; the budget is
// sized for the CPU, not for the CLI.
//
// It is also not what catches a hang: `spawnSync` blocks the event loop, so the
// test timeout can only notice once the child has already exited. The child's
// own kill timeout below (`SPAWN_TIMEOUT_MS`) is what bounds a CLI that waits
// for something — a browser, a request — and it fails the case by name.
vi.setConfig({ testTimeout: 120_000 });
const SPAWN_TIMEOUT_MS = 20_000;

interface Run {
  status: number;
  stdout: string;
  stderr: string;
}

function oxyc(...args: string[]): Run {
  return oxycEnv({}, ...args);
}

/** `oxyc` with these variables over the isolated environment below. */
function oxycEnv(extra: Record<string, string>, ...args: string[]): Run {
  if (!existsSync(BIN)) {
    throw new Error(
      `${BIN} is missing — run \`pnpm build\` (or \`pnpm test\`, which builds first)`
    );
  }
  const r = spawnSync(process.execPath, [BIN, ...args], {
    encoding: "utf8",
    env: {
      ...process.env,
      // Point every lookup at a directory that does not exist, so nothing here
      // can read a developer's real credentials or reach a real deployment.
      OXY_CREDENTIALS_PATH: join(BIN, "..", "__no_such_credentials__.json"),
      OXYC_CACHE_DIR: join(BIN, "..", "__no_such_cache__"),
      OXY_TOKEN: "",
      // An approver exported in the developer's shell would turn a plain case into a usage error.
      OXY_APPROVER: "",
      // CI is a Linux box with no display, which `oxyc login` would read as
      // headless and switch to the device code; these cases pin the browser.
      OXYC_HEADLESS: "0",
      NO_COLOR: "1",
      // The bare-customer cases reach `launch`, which would otherwise spawn a
      // real `claude` process. Dry-run prints the command instead — the same
      // resolution work, none of the side effect.
      OXYC_DRY_RUN: "1",
      // A dossier root under the build dir, so a launch cannot clone into a
      // developer's real `~/.oxyc`.
      OXYC_DOSSIER_ROOT: join(BIN, "..", "__no_such_dossiers__"),
      ...extra
    },
    timeout: SPAWN_TIMEOUT_MS
  });
  if (r.error || r.signal) {
    throw new Error(
      `oxyc ${args.join(" ")} did not exit on its own within ${SPAWN_TIMEOUT_MS}ms (${r.error?.message ?? r.signal})`
    );
  }
  return { status: r.status ?? -1, stdout: r.stdout ?? "", stderr: r.stderr ?? "" };
}

describe("exit codes", () => {
  it("succeeds on help and version", () => {
    expect(oxyc("--help").status).toBe(ExitCode.OK);
    expect(oxyc("--version").status).toBe(ExitCode.OK);
    expect(oxyc("api", "--help").status).toBe(ExitCode.OK);
    expect(oxyc("exit-codes").status).toBe(ExitCode.OK);
  });

  /**
   * `2` means "you called it wrong, stop"; `1` means "it failed, maybe retry".
   * commander's `exitOverride` does not reach subcommands, so this was 1 until
   * it was applied recursively.
   */
  it("reports a usage error as USAGE, on every command in the tree", () => {
    expect(oxyc("api", "user", "--nonsense").status).toBe(ExitCode.USAGE);
    expect(oxyc("routes", "--nonsense").status).toBe(ExitCode.USAGE);
    expect(oxyc("api").status).toBe(ExitCode.USAGE); // missing required <path>
  });

  /** Every verb Slice C added, missing its required argument(s). */
  it("reports a usage error for each new sandbox command, missing its arguments", () => {
    expect(oxyc("env", "create").status).toBe(ExitCode.USAGE);
    expect(oxyc("env", "list").status).toBe(ExitCode.USAGE);
    expect(oxyc("env", "show").status).toBe(ExitCode.USAGE);
    expect(oxyc("env", "delete").status).toBe(ExitCode.USAGE);
    expect(oxyc("fn", "call").status).toBe(ExitCode.USAGE);
    expect(oxyc("invocations", "list").status).toBe(ExitCode.USAGE);
    expect(oxyc("invocations", "held").status).toBe(ExitCode.USAGE);
    expect(oxyc("logs").status).toBe(ExitCode.USAGE);
  });

  it("reports a usage error for each new preview command, missing its arguments", () => {
    expect(oxyc("preview", "create").status).toBe(ExitCode.USAGE);
    expect(oxyc("preview", "show").status).toBe(ExitCode.USAGE);
    expect(oxyc("preview", "delete").status).toBe(ExitCode.USAGE);
    expect(oxyc("preview", "checks").status).toBe(ExitCode.USAGE);
    expect(oxyc("preview", "run").status).toBe(ExitCode.USAGE);
    expect(oxyc("preview", "runs", "list").status).toBe(ExitCode.USAGE);
    expect(oxyc("preview", "runs", "show").status).toBe(ExitCode.USAGE);
  });

  /**
   * `tokens create --agent`: every argument is checked before a browser opens,
   * which is what lets these run here at all. A case that got past the check
   * would open a real browser and wait five minutes.
   */
  it("checks tokens create --agent's arguments before any browser opens", () => {
    const both = oxyc("tokens", "create", "--agent", "--sandbox-agent", "--app", "acme/store");
    expect(both.status).toBe(ExitCode.USAGE);
    expect(both.stderr).toContain("--agent and --sandbox-agent are two different tokens");
    expect(both.stdout).toBe("");

    const hours = oxyc("tokens", "create", "--agent", "--hours", "200");
    expect(hours.status).toBe(ExitCode.USAGE);
    expect(hours.stderr).toContain("is not a whole number from 1 to 168");

    const name = oxyc("tokens", "create", "--agent", "--standing", "--name", " ");
    expect(name.status).toBe(ExitCode.USAGE);
    expect(name.stderr).toContain("--name is empty");

    // An agent token names no apps: that flag belongs to the other token.
    const apps = oxyc("tokens", "create", "--agent", "--app", "acme/store");
    expect(apps.status).toBe(ExitCode.USAGE);
    expect(apps.stderr).toContain("--app is only valid with --sandbox-agent");
  });

  it("refuses --standing anywhere but on --agent", () => {
    for (const args of [
      ["tokens", "create", "--standing"],
      ["tokens", "create", "--sandbox-agent", "--app", "acme/store", "--standing"]
    ]) {
      const r = oxyc(...args);
      expect(r.status, args.join(" ")).toBe(ExitCode.USAGE);
      expect(r.stderr).toContain("--standing is only valid with --agent");
      expect(r.stdout).toBe("");
    }
  });

  /** `--approver` names who approves a device-code request, so it needs `--no-browser`. */
  it("refuses --approver without --no-browser, before any browser opens", () => {
    for (const args of [
      ["tokens", "create", "--agent", "--approver", "ada@example.com"],
      [
        "tokens",
        "create",
        "--sandbox-agent",
        "--app",
        "acme/store",
        "--approver",
        "ada@example.com"
      ],
      ["tokens", "create", "--approver", "ada@example.com"],
      ["login", "--approver", "ada@example.com"]
    ]) {
      const r = oxyc(...args);
      expect(r.status, args.join(" ")).toBe(ExitCode.USAGE);
      expect(r.stderr).toContain("--approver is only valid with --no-browser");
      expect(r.stdout).toBe("");
    }
  });

  it("refuses an --approver that cannot be an email, before any request", () => {
    for (const args of [
      ["tokens", "create", "--agent", "--no-browser", "--approver", "not-an-email"],
      ["login", "--no-browser", "--approver", "ada@"]
    ]) {
      const r = oxyc(...args);
      expect(r.status, args.join(" ")).toBe(ExitCode.USAGE);
      expect(r.stderr).toContain("--approver must be an email address");
      expect(r.stdout).toBe("");
    }
  });

  it("refuses an approval on a CI runner at once, as AUTH, instead of waiting for nobody", () => {
    for (const args of [
      ["login"],
      ["tokens", "create", "--agent"],
      ["tokens", "create", "--sandbox-agent", "--app", "acme/store"]
    ]) {
      // An exported approver is not the flag: it would be dropped, so nobody would be told.
      const r = oxycEnv(
        { OXYC_HEADLESS: "", CI: "true", GITHUB_ACTIONS: "true", OXY_APPROVER: "ada@example.com" },
        ...args
      );
      expect(r.status, args.join(" ")).toBe(ExitCode.AUTH);
      expect(r.stderr).toContain("nobody on this GitHub Actions runner can approve");
      expect(r.stderr).toContain("--service-account");
      expect(r.stdout).toBe("");
    }
  });

  it("refuses --no-wait where there is nothing to come back for, before any request", () => {
    for (const [args, says] of [
      [["login", "--no-wait", "--browser"], "--no-wait is only valid with the device code"],
      [["login", "--no-wait", "--login-env", "staging"], "--no-wait starts one login on one env"],
      [["login", "--no-wait", "--assume", "acme", "-r", "why"], "--no-wait starts one login"]
    ] as const) {
      const r = oxyc(...args);
      expect(r.status, args.join(" ")).toBe(ExitCode.USAGE);
      expect(r.stderr).toContain(says);
      expect(r.stdout).toBe("");
    }
  });

  it("still refuses the mint's flags on a plain tokens create", () => {
    const r = oxyc("tokens", "create", "--hours", "8");
    expect(r.status).toBe(ExitCode.USAGE);
    expect(r.stderr).toContain("only valid with --agent or --sandbox-agent");
  });

  /** `requireRunKind` refuses before any request — the same shape `--app-env` refusals take. */
  it("rejects a run kind oxyc cannot start as USAGE, before any request", () => {
    const r = oxyc(
      "preview",
      "run",
      "feature/x",
      "transform_build",
      "some.automation.yml",
      "--env",
      "production"
    );
    expect(r.status).toBe(ExitCode.USAGE);
    expect(r.stderr).toMatch(/not a run kind/);
  });

  /** A malformed `--app-env` is caught client-side, before any request — exit 2, not a network error. */
  it("rejects a malformed --app-env as USAGE on every verb that takes one", () => {
    for (const args of [
      ["fn", "call", "acme/store", "f", "--app-env", "not-valid", "--env", "production"],
      ["checks", "run", "acme/store", "--app-env", "not-valid", "--env", "production"],
      ["invocations", "list", "acme/store", "--app-env", "not-valid", "--env", "production"],
      ["logs", "acme/store", "--app-env", "not-valid", "--env", "production"],
      ["env", "create", "acme/store", "not-valid", "--env", "production"],
      ["env", "delete", "acme/store", "staging", "--yes", "--env", "production"]
    ]) {
      const r = oxyc(...args);
      expect(r.status, `oxyc ${args.join(" ")}`).toBe(ExitCode.USAGE);
    }
  });

  it("reports a missing credential as AUTH, with the login command", () => {
    const r = oxyc("api", "user", "--env", "production");
    expect(r.status).toBe(ExitCode.AUTH);
    expect(r.stderr).toMatch(/not authenticated/);
    expect(r.stderr).toMatch(/oxyc login/);
  });

  /**
   * `login-link`'s stdout is read by `$(…)` and handed to a browser, so every
   * failure has to leave it empty: the usage error that comes before the
   * credential is asked for, and the missing credential itself.
   */
  it("login-link: a --next off the deployment is USAGE before the credential; no login is AUTH", () => {
    const usage = oxyc("login-link", "--next", "//evil.test/ide", "--env", "production");
    expect(usage.status).toBe(ExitCode.USAGE);
    expect(usage.stderr).toMatch(/not a path on the deployment/);
    expect(usage.stdout).toBe("");

    const auth = oxyc("login-link", "--next", "/ide", "--env", "production");
    expect(auth.status).toBe(ExitCode.AUTH);
    expect(auth.stderr).toMatch(/oxyc login/);
    expect(auth.stdout).toBe("");
  });

  it("refuses an unresolvable placeholder before making a request", () => {
    const r = oxyc("api", "{workspace}/threads", "--env", "production");
    expect(r.status).toBe(ExitCode.USAGE);
    expect(r.stderr).toMatch(/could not resolve \{workspace\}/);
  });

  it("names an unknown placeholder as unknown, not as unresolved", () => {
    const r = oxyc("api", "{nonsense}/x", "--env", "production");
    expect(r.stderr).toMatch(/unknown placeholder/);
  });
});

describe("apps", () => {
  it("is a command group with its subcommands", () => {
    const r = oxyc("apps", "--help");
    expect(r.status).toBe(ExitCode.OK);
    for (const sub of [
      "list",
      "show",
      "builds",
      "health",
      "usage",
      "drift",
      "domains",
      "pause",
      "resume",
      "pauses",
      "failures"
    ]) {
      expect(r.stdout, `apps --help never mentions ${sub}`).toMatch(
        new RegExp(`^  ${sub}\\b`, "m")
      );
    }
  });

  /**
   * Checked before the credential: with no login, a mistyped invocation must
   * still answer "you called it wrong" (2), not "log in" (4) — an agent that
   * logs in and retries the same wrong command has learned nothing.
   */
  it("reports a wrong invocation as USAGE before it asks for a credential", () => {
    expect(oxyc("apps", "list", "--nonsense").status).toBe(ExitCode.USAGE);
    expect(oxyc("apps", "show").status).toBe(ExitCode.USAGE); // missing <app>
    expect(oxyc("apps", "list", "--published", "--draft").status).toBe(ExitCode.USAGE);
    expect(oxyc("apps", "health", "acme/store", "--needs-attention").status).toBe(ExitCode.USAGE);
    for (const sub of ["show", "builds", "health", "usage", "drift"]) {
      const r = oxyc("apps", sub, "not-an-app-reference");
      expect(r.status, `apps ${sub}`).toBe(ExitCode.USAGE);
      expect(r.stderr).toMatch(/does not name an app/);
    }
    // `domains` lists by default, so its bare form takes <app> too.
    for (const args of [
      ["domains", "not-an-app-reference"],
      ["domains", "list", "not-an-app-reference"],
      ["domains", "add", "not-an-app-reference", "app.acme.com"],
      ["domains", "verify", "not-an-app-reference", "app.acme.com"],
      ["domains", "remove", "not-an-app-reference", "app.acme.com"]
    ]) {
      const r = oxyc("apps", ...args);
      expect(r.status, `apps ${args.join(" ")}`).toBe(ExitCode.USAGE);
      expect(r.stderr).toMatch(/does not name an app/);
    }
    expect(oxyc("apps", "domains").status).toBe(ExitCode.USAGE); // missing <app>
  });

  it("reports a wrong pause or failures invocation as USAGE before it asks for a credential", () => {
    for (const sub of ["pause", "resume", "pauses"]) {
      const r = oxyc("apps", sub, "not-an-app-reference");
      expect(r.status, `apps ${sub}`).toBe(ExitCode.USAGE);
      expect(r.stderr).toMatch(/does not name an app/);
    }
    expect(oxyc("apps", "failures", "--app", "not-an-app-reference").status).toBe(ExitCode.USAGE);
    expect(oxyc("apps", "failures", "--since", "9d").status).toBe(ExitCode.USAGE);
    expect(oxyc("apps", "pause", "acme/store", "--schedule-only").status).toBe(ExitCode.USAGE);
    expect(oxyc("apps", "pause", "acme/store", "--function", "sync").status).toBe(ExitCode.USAGE);
  });

  it("reports a wrong domains add invocation as USAGE before it asks for a credential", () => {
    expect(oxyc("apps", "domains", "add", "acme/store").status).toBe(ExitCode.USAGE);
    expect(oxyc("apps", "domains", "add", "acme/store", "https://app.acme.com/").status).toBe(
      ExitCode.USAGE
    );
  });

  it("reports a missing credential as AUTH, with the login command", () => {
    for (const args of [
      ["list"],
      ["show", "acme/store"],
      ["health"],
      ["drift"],
      ["domains", "acme/store"],
      ["domains", "add", "acme/store", "app.acme.com"],
      ["domains", "verify", "acme/store", "app.acme.com"],
      ["domains", "remove", "acme/store", "app.acme.com"],
      ["pause", "acme/store"],
      ["resume", "acme/store"],
      ["pauses", "acme/store"],
      ["failures"]
    ]) {
      const r = oxyc("apps", ...args, "--env", "production");
      expect(r.status, `apps ${args.join(" ")}`).toBe(ExitCode.AUTH);
      expect(r.stderr).toMatch(/oxyc login/);
      expect(r.stdout).toBe("");
    }
  });
});

describe("stream discipline", () => {
  /**
   * The rule that makes this tool pipeable: stdout carries the answer and
   * nothing else. commander writes usage errors to stdout by default, which
   * would land them in the middle of piped JSON.
   */
  it("keeps stdout empty on every failure path", () => {
    for (const args of [
      ["nosuchcommand"],
      ["api", "user", "--nonsense"],
      ["api", "user", "--env", "production"],
      ["api", "{workspace}/x", "--env", "production"]
    ]) {
      const r = oxyc(...args);
      expect(r.stdout, `stdout polluted by: oxyc ${args.join(" ")}`).toBe("");
      expect(r.stderr.length).toBeGreaterThan(0);
    }
  });

  /**
   * help-after-error is a FAILURE path — commander routes it through
   * `writeErr`, which stays on stderr so `oxyc <typo> | jq` sees nothing.
   */
  it("keeps help-after-error on stderr, unlike requested help", () => {
    const r = oxyc("api", "user", "--nonsense");
    expect(r.stdout).toBe("");
    expect(r.stderr).toMatch(/oxyc --help/);
  });
});

describe("mode mixing", () => {
  /** Each of these REPLACES the output, so combining two silently picks one. */
  it("refuses two flags that both replace the output", () => {
    expect(oxyc("api", "user", "--jq", ".", "--silent").status).toBe(ExitCode.USAGE);
    expect(oxyc("api", "user", "--silent", "--verbose").status).toBe(ExitCode.USAGE);
  });

  it("refuses --slurp without --paginate, which it has no meaning without", () => {
    const r = oxyc("api", "user", "--slurp", "--env", "production");
    expect(r.status).toBe(ExitCode.USAGE);
    expect(r.stderr).toMatch(/--slurp requires --paginate/);
  });

  it("refuses --input together with -f, rather than silently picking one", () => {
    const r = oxyc("api", "x", "--input", "-", "-f", "a=1", "--env", "production");
    expect(r.status).toBe(ExitCode.USAGE);
  });

  /** `--md` composes with `--jq` by design: jq selects, md renders. */
  it("allows --jq with --md", () => {
    // Fails on auth, not on usage — which is the point: it got past parsing.
    expect(oxyc("api", "user", "--jq", ".", "--md", "--env", "production").status).toBe(
      ExitCode.AUTH
    );
  });
});

describe("the bare-customer form", () => {
  /**
   * `oxyc pokehouse` means `oxyc launch pokehouse`, which is what people type
   * all day. A real command must still be a command — `oxyc routes` must never
   * be read as a customer named "routes".
   */
  it("does not swallow a real command", () => {
    expect(oxyc("routes", "--help").status).toBe(ExitCode.OK);
    expect(oxyc("doctor", "--help").status).toBe(ExitCode.OK);
    expect(oxyc("rm", "--help").status).toBe(ExitCode.OK); // an alias
  });

  /** The four names Slice C added — none should rewrite to `launch <name>`. */
  it("does not swallow a new sandbox command name", () => {
    expect(oxyc("env", "--help").status).toBe(ExitCode.OK);
    expect(oxyc("fn", "--help").status).toBe(ExitCode.OK);
    expect(oxyc("invocations", "--help").status).toBe(ExitCode.OK);
    expect(oxyc("logs", "--help").status).toBe(ExitCode.OK);
  });

  it("does not swallow the new preview command name", () => {
    expect(oxyc("preview", "--help").status).toBe(ExitCode.OK);
  });

  /**
   * `oxyc events` calls the staff endpoints over app events, which ship with
   * this version's server, so the group is registered (`commands/events-cli.ts`):
   * help offers it, and `oxyc events --help` lists its verbs.
   */
  it("offers `oxyc events` now that its endpoints exist", () => {
    expect(oxyc("--help").stdout).toMatch(/^\s+events\b/m);
    const help = oxyc("events", "--help");
    expect(help.status).toBe(ExitCode.OK);
    expect(help.stdout).toMatch(/listener health/);
    for (const verb of [
      "ls",
      "show",
      "find",
      "tail",
      "dead",
      "redeliver",
      "replay",
      "discard",
      "purge"
    ]) {
      expect(help.stdout).toMatch(new RegExp(`^\\s+${verb}\\b`, "m"));
    }
  });

  it("does not swallow a flag", () => {
    expect(oxyc("--version").status).toBe(ExitCode.OK);
  });

  /**
   * THE COST OF THE BARE FORM, and the thing that makes it bearable: without
   * this, `oxyc rotues` rewrites to `launch rotues` and comes back "unknown
   * customer rotues" — an error about the wrong thing entirely.
   */
  it("reports a near-miss as a mistyped COMMAND, not an unknown customer", () => {
    const r = oxyc("rotues");
    expect(r.status).toBe(ExitCode.USAGE);
    expect(r.stderr).toMatch(/unknown command/);
    expect(r.stderr).toMatch(/did you mean `oxyc routes`/);
    // …and it still says how to reach a customer that really is called that.
    expect(r.stderr).toMatch(/oxyc launch rotues/);
  });

  it("suggests for a dropped, doubled or transposed letter", () => {
    for (const [typo, meant] of [
      ["doctro", "doctor"],
      ["schem", "schema"],
      ["openapii", "openapi"]
    ]) {
      expect(oxyc(typo as string).stderr, typo).toMatch(new RegExp(`oxyc ${meant}`));
    }
  });
});

describe("help", () => {
  /**
   * Requested help is the ANSWER, so it goes to stdout: `oxyc api --help |
   * less` and `oxyc routes --help | grep workspaces` have to work. Only
   * commander's error path is redirected to stderr.
   *
   * ASSERTED ON STDOUT, not on the exit code. An earlier version of this file
   * checked `status` alone, so re-collapsing `writeOut` onto stderr — the exact
   * bug this pins — passed the entire suite.
   */
  it("writes requested help to stdout, so it can be piped", () => {
    for (const args of [
      ["--help"],
      ["api", "--help"],
      ["routes", "--help"],
      ["env", "--help"],
      ["env", "create", "--help"],
      ["env", "delete", "--help"],
      ["env", "schedules", "--help"],
      ["fn", "--help"],
      ["fn", "call", "--help"],
      ["fn", "run", "--help"],
      ["invocations", "--help"],
      ["logs", "--help"],
      ["login-link", "--help"]
    ]) {
      const r = oxyc(...args);
      expect(r.status, `oxyc ${args.join(" ")}`).toBe(ExitCode.OK);
      expect(r.stdout.length, `oxyc ${args.join(" ")} wrote no help to stdout`).toBeGreaterThan(10);
      expect(r.stderr, `oxyc ${args.join(" ")} leaked help to stderr`).toBe("");
    }
    expect(oxyc("--version").stdout.trim()).toMatch(/^\d+\.\d+\.\d+$/);
  });

  /**
   * The Rust `oxy api --help` appended all ~600 routes to its epilogue, which
   * cost several thousand tokens before the first request. Discovery lives in
   * `oxyc routes <filter>` instead, and help must stay short.
   */
  it("stays short enough to read — discovery is a command, not an epilogue", () => {
    // One line per command; the bound guards against an epilogue, not against a command.
    expect(oxyc("--help").stdout.split("\n").length).toBeLessThan(80);
    expect(oxyc("api", "--help").stdout.split("\n").length).toBeLessThan(90);
  });

  it("documents every exit code the contract defines", () => {
    const out = oxyc("exit-codes").stdout;
    for (const code of Object.values(ExitCode)) {
      expect(out, `exit code ${code} is undocumented`).toMatch(new RegExp(`^${code}\\s`, "m"));
    }
  });
});

describe("cache clear", () => {
  /**
   * The command somebody runs when they are not sure what is cached must not
   * be the one that throws at them. `clearAllCaches` swept the root with
   * `readdirSync` and no guard, so a machine that had never cached anything
   * got `ENOENT … scandir` and exit 1 — a regression from the fix that made
   * the command clear more than responses.
   */
  it("succeeds against a cache root that has never existed", () => {
    const absent = join(mkdtempSync(join(tmpdir(), "oxyc-nocache-")), "never-created");
    const r = spawnSync(process.execPath, [BIN, "cache", "clear"], {
      encoding: "utf8",
      env: { ...process.env, OXYC_CACHE_DIR: absent, NO_COLOR: "1" },
      timeout: SPAWN_TIMEOUT_MS
    });
    expect(r.status).toBe(ExitCode.OK);
    expect(r.stderr).toMatch(/nothing cached/);
  });

  it("drops what the commands that run an app keep, and nothing that is not oxyc's", () => {
    const root = mkdtempSync(join(tmpdir(), "oxyc-cache-"));
    const kept = ["compare", "first-user", "model-check", "press", "tools"];
    for (const name of [...kept, "photos"])
      mkdirSync(join(root, name, "inside"), { recursive: true });
    const r = spawnSync(process.execPath, [BIN, "cache", "clear"], {
      encoding: "utf8",
      env: { ...process.env, OXYC_CACHE_DIR: root, NO_COLOR: "1" },
      timeout: SPAWN_TIMEOUT_MS
    });
    expect(r.stderr).toContain(`cleared: ${kept.join(", ")}`);
    expect(r.stderr).toMatch(/left alone \(not written by oxyc\): photos$/m);
    expect(readdirSync(root)).toEqual(["photos"]);
  });
});

describe("guide", () => {
  /**
   * The one mechanism that reaches ANY agent in ANY harness with no install
   * step. It is only useful if it is complete enough to act on, so this pins
   * the parts an agent cannot work out on its own.
   */
  it("carries the discovery loop, the placeholders and the exit codes", () => {
    const r = oxyc("guide");
    expect(r.status).toBe(ExitCode.OK);
    for (const must of [
      "oxyc routes",
      "oxyc schema",
      "{workspace}",
      "--jq",
      "--md",
      "sql/query",
      "whoami"
    ]) {
      expect(r.stdout, `the guide never mentions ${must}`).toContain(must);
    }
  });

  /**
   * The guide's examples are pasted verbatim into an agent's context — a flag
   * that does not exist there is an agent chasing a usage error on its first
   * try. `--data` has no `-d` short form, and the guide said `-d '{}'` for the
   * fn call example until this caught it; pinned generically (against the
   * verb's own `--help`) so the next drift, on this line or any flag it uses,
   * fails here instead of in front of an agent.
   */
  it("the fn call example uses a flag fn call --help actually lists", () => {
    // Exact-token comparison, not substring: `--data` contains the two
    // characters "-d", so a naive `help.includes(flag)` would have let a
    // bare `-d` (no such short form) through as a false pass.
    const flagToken = /(--[a-z][a-z-]*|(?<![\w-])-[a-zA-Z])/g;
    const guideLine = oxyc("guide")
      .stdout.split("\n")
      .find((l) => l.includes("oxyc fn call"));
    expect(guideLine, "the guide dropped its fn call example").toBeDefined();
    const guideFlags = [...(guideLine ?? "").matchAll(flagToken)].map((m) => m[0]);
    expect(guideFlags.length).toBeGreaterThan(0);
    const helpFlags = new Set(
      [...oxyc("fn", "call", "--help").stdout.matchAll(flagToken)].map((m) => m[0])
    );
    for (const flag of guideFlags) {
      expect(
        helpFlags.has(flag),
        `the guide's fn call example uses ${flag}, which \`oxyc fn call --help\` does not list`
      ).toBe(true);
    }
  });

  /** Every documented exit code, so an agent can branch without a second call. */
  it("lists every exit code the contract defines", () => {
    const out = oxyc("guide").stdout;
    for (const code of Object.values(ExitCode)) {
      expect(out, `exit code ${code} is missing from the guide`).toMatch(
        new RegExp(`\\b${code}\\b`)
      );
    }
  });

  /** It goes on stdout, because the whole point is `oxyc guide >> AGENTS.md`. */
  it("writes to stdout so it can be redirected into a file", () => {
    const r = oxyc("guide");
    expect(r.stdout.length).toBeGreaterThan(500);
    expect(r.stderr).toBe("");
  });

  /**
   * It lands in a context window on every turn, so each line has to earn its
   * place — the detail belongs behind `routes` and `schema`. Raised from 70
   * to 85, deliberately, when the sandbox-MCP note and a six-line "Workspace
   * previews" block (mirroring "Sandboxes") were added — both loops are new
   * capabilities worth their lines, not padding; the ceiling still catches
   * the next addition that is not. And from 85 to 86 for `login-link`: one
   * line, and the only place an agent learns it can have a signed-in browser
   * on a deployed environment before it has gone looking for one. And from 86
   * to 92 for "An agent's own token": which of the two an agent mints, and
   * that it never runs on the person's login — the one section whose absence
   * sends an agent to `oxyc login`. Two lines of it moved up from Sandboxes.
   */
  it("stays short enough to sit in a context file", () => {
    expect(oxyc("guide").stdout.split("\n").length).toBeLessThan(92);
  });

  /**
   * An agent that reads only this page must come away knowing it has a token
   * of its own to mint, which one, and that exit 4 on it is not a cue to log in.
   */
  it("says which token an agent mints, and that it never runs on the person's login", () => {
    const out = oxyc("guide").stdout;
    expect(out).toContain("never the person's `oxyc login`");
    expect(out).toContain("oxyc tokens create --sandbox-agent --app <org>/<app>");
    expect(out).toContain("oxyc tokens create --agent");
    expect(out).toContain("pass `--token-env OXY_TOKEN` to every command");
    expect(out).toContain("oxyc tokens revoke --current");

    // Exit 4 says both cases: a person logs in, an agent stops.
    const four = out.split("\n").find((line) => /^\s+4 /.test(line)) ?? "";
    expect(four).toContain("a person logs in");
    expect(four).toMatch(/an agent on its own token STOPS and reports/);
  });

  /**
   * The sandbox loop named its deployment three ways: the mint and `env
   * create` said nothing (production), `publish` said `--env dev`. An agent
   * that pasted it minted a token for one deployment and published to another.
   */
  it("names the deployment the same way on every line of the agent loops", () => {
    const lines = oxyc("guide").stdout.split("\n");
    const start = lines.findIndex((line) => line.startsWith("### An agent's own token"));
    const end = lines.findIndex((line) => line.startsWith("### Workspace previews"));
    expect(start).toBeGreaterThan(-1);
    expect(end).toBeGreaterThan(start);
    const commands = lines.slice(start, end).filter((line) => /^ {4}\S/.test(line));
    expect(commands.length).toBeGreaterThanOrEqual(9);
    for (const command of commands) {
      expect(command, command).toContain("--env <deployment>");
      expect(command, command).not.toMatch(/--env (dev|staging|production)\b/);
    }
    // Said once, where the loop starts: leaving it out is production.
    expect(lines.slice(start, end).join("\n")).toContain("omitted, it is production");
  });

  /** Every flag those lines use is one the command's own --help lists. */
  it("uses only flags each command of the agent loops actually takes", () => {
    const flagToken = /(--[a-z][a-z-]*)/g;
    const lines = oxyc("guide").stdout.split("\n");
    const start = lines.findIndex((line) => line.startsWith("### An agent's own token"));
    const end = lines.findIndex((line) => line.startsWith("### Workspace previews"));
    const verbs: [RegExp, string[]][] = [
      [/oxyc tokens create/, ["tokens", "create"]],
      [/oxyc tokens revoke/, ["tokens", "revoke"]],
      [/oxyc env create/, ["env", "create"]],
      [/oxyc publish/, ["publish"]],
      [/oxyc fn call/, ["fn", "call"]],
      [/oxyc checks run/, ["checks", "run"]],
      [/oxyc invocations held/, ["invocations", "held"]],
      [/oxyc env delete/, ["env", "delete"]]
    ];
    for (const line of lines.slice(start, end).filter((each) => /^ {4}\S/.test(each))) {
      const verb = verbs.find(([pattern]) => pattern.test(line));
      expect(verb, `no --help to check this line against: ${line}`).toBeDefined();
      const help = new Set(
        [...oxyc(...(verb?.[1] ?? []), "--help").stdout.matchAll(flagToken)].map((m) => m[0])
      );
      // The command itself, without its trailing comment.
      const used = [...(line.split("#")[0] ?? "").matchAll(flagToken)].map((m) => m[0]);
      for (const flag of used) {
        expect(help.has(flag), `${verb?.[1].join(" ")} --help does not list ${flag}`).toBe(true);
      }
    }
  });
});

/**
 * `oxyc --version` and `package.json` must be the same number.
 *
 * They were not, and nothing noticed: `main.ts` carried `.version("0.1.0")` as
 * a literal, so a release bump in the manifest would have published a package
 * that reports the previous version forever. This is asserted through the built
 * PROGRAM rather than against the generated constant, because the constant
 * agreeing with itself proves nothing — what a user reads is the output of the
 * binary they installed, and for the standalone build `--version` is the ONLY
 * way to tell what they have.
 */
describe("--version", () => {
  it("reports exactly what package.json says", () => {
    const manifest = JSON.parse(
      readFileSync(resolve(dirname(BIN), "..", "package.json"), "utf8")
    ) as { version: string };

    const r = oxyc("--version");
    expect(r.status).toBe(ExitCode.OK);
    expect(r.stdout.trim()).toBe(manifest.version);
  });
});

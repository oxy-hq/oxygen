/**
 * Wires `oxyc mail …` onto the program, split out of `main.ts` for the same
 * reason `flags-cli.ts` is.
 */

import type { Command } from "commander";
import { createContext } from "../context/resolve.js";
import type { Wiring } from "./flags-cli.js";
import {
  runMailAddress,
  runMailDeliver,
  runMailDiscard,
  runMailHeld,
  runMailRelease
} from "./mail.js";

type Opts = Record<string, unknown>;

const HELP = `
An app's inbound mail: a message sent to its address starts the function that declares
\`mail\` in oxy-app.json. <app> is <org>/<app>; --app-env names the environment
(production when left out; \`deliver\` refuses production).

  oxyc mail address acme/receipts --app-env staging          where mail for this environment goes
  oxyc mail deliver acme/receipts --app-env dev-a1 --file m.eml   a test delivery of one raw message
  oxyc mail held acme/receipts                               messages held back (sender, reason)
  oxyc mail release acme/receipts m_01HX --app-env staging   deliver one held message
  oxyc mail discard acme/receipts m_01HX --yes               delete one held message for good

\`deliver\` runs the real pipeline with every receiver verdict not_checked and test: true; the
message is at most 30 MiB. It answers delivered (the run id), held (the reason), or one of
no_such_address (exit 5), unreadable (6), paused (7, retry later), dropped (1; the reason is
virus, or held_full when the environment already holds 500 held messages). An attachment
that is a program, or an archive that expands past 200 MiB, is left out and named to the
function in \`skipped\`.`;

export function registerMail(program: Command, w: Wiring): void {
  const mail = program
    .command("mail")
    .description("an app's inbound mail address, test deliveries and held messages")
    .addHelpText("after", HELP);

  const verb = (spec: string, description: string) =>
    w
      .withGlobals(mail.command(spec).description(description))
      .option(
        "--app-env <environment>",
        "the environment: staging or dev-<handle> (default production)"
      )
      .option("--json", "emit the server's answer as JSON");
  const ctx = (opts: Opts) => createContext(w.globals(opts));
  const base = (opts: Opts) => ({
    appEnv: opts.appEnv as string | undefined,
    json: Boolean(opts.json)
  });

  verb("address <app>", "the address mail for this app and environment goes to").action(
    async (app: string, opts: Opts) => {
      await runMailAddress(ctx(opts), app, base(opts));
    }
  );

  verb("deliver <app>", "a test delivery of one raw message (.eml), never to production")
    .requiredOption("--file <message.eml>", "the raw RFC 822 message (at most 30 MiB)")
    .action(async (app: string, opts: Opts) => {
      await runMailDeliver(ctx(opts), app, { ...base(opts), file: String(opts.file) });
    });

  verb("held <app>", "the messages held back, newest first, with why").action(
    async (app: string, opts: Opts) => {
      await runMailHeld(ctx(opts), app, base(opts));
    }
  );

  verb("release <app> <id>", "deliver one held message as it would have been").action(
    async (app: string, id: string, opts: Opts) => {
      await runMailRelease(ctx(opts), app, id, base(opts));
    }
  );

  verb("discard <app> <id>", "delete one held message for good")
    .option("--yes", "confirm: a discarded message cannot be released")
    .action(async (app: string, id: string, opts: Opts) => {
      await runMailDiscard(ctx(opts), app, id, { ...base(opts), yes: Boolean(opts.yes) });
    });
}

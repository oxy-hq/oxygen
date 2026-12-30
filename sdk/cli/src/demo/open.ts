/**
 * An app opened on this machine on made-up data: its built pages, the rows
 * behind them, its own functions and tables, all living on the same day.
 *
 * It is for looking and trying. It says nothing about whether a build may go
 * live: that is judged on the platform, by the promote checks.
 */

import { PAGE_SCRIPTS } from "../generated/page-scripts.js";
import { firstOf, frameAnswers } from "../local-app/answers.js";
import type { LocalApp } from "../local-app/app.js";
import type { DataCall } from "../local-app/calls.js";
import { type ServedApp, serveApp } from "../local-app/serve.js";
import { type SampleData, sampleData } from "../sample-data/index.js";
import type { FunctionRun } from "../sample-data/own-functions.js";
import { clockScript } from "./clock.js";
import type { Heard } from "./troubles.js";

/**
 * A page reaches nothing but this server, also in the person's own browser. A
 * font or a map of another host stays away, and so does what a page would report.
 */
const NOWHERE_ELSE =
  "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'self' 'unsafe-inline' " +
  "'unsafe-eval' data: blob:; form-action 'self'\">";

const MARK = `<script>${PAGE_SCRIPTS["made-up"]}</script>`;

export interface ServeDemo {
  port?: number;
  /** Told of every call a page makes, once it is answered. */
  hear(heard: Heard): void;
}

export interface Demo {
  app: LocalApp;
  sample: SampleData;
  /** Serve its pages. Whoever looks at the same time gets a server of their own. */
  serve(options: ServeDemo): Promise<ServedApp>;
  close(): Promise<void>;
}

/** `now` is for a process that lives on another day (`moveClock`): the pages then do too. */
export async function openDemo(app: LocalApp, { now }: { now?: number } = {}): Promise<Demo> {
  const sample = await sampleData(app, { now: Date.now() });
  const runs = new WeakMap<DataCall, FunctionRun>();
  sample.own.onRun((run) => runs.set(run.call, run));
  const answer = firstOf(frameAnswers(app), sample.answer);
  const head = [NOWHERE_ELSE, now === undefined ? "" : clockScript(now), MARK].join("");
  const servers: ServedApp[] = [];
  return {
    app,
    sample,
    serve: async ({ port, hear }) => {
      const tell = (call: DataCall, found: Heard["answer"]) =>
        hear({ call, answer: found, run: runs.get(call) });
      const files = sample.own.files;
      const served = await serveApp(app, { answer, port, head, hear: tell, files });
      servers.push(served);
      return served;
    },
    close: async () => {
      await Promise.all(servers.map((served) => served.close()));
      await sample.close();
    }
  };
}

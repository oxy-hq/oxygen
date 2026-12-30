/**
 * Made-up data for an app: every question its pages ask is answered from rows
 * that belong to nobody. Only a name that the data model gives as a sample may
 * be a real one: apps look for some of them.
 *
 * The app's data model is the real one, and so are its own functions and the
 * tables its migrations make. Only what is in the tables is made up: a value
 * follows from its column, the thing the row is about and the day, so two
 * tables that name one item agree on it, and the same question has the same
 * answer every time.
 */

import { type Answer, type AnswerSource, messageOf, rowsAnswer } from "../local-app/answers.js";
import type { LocalApp } from "../local-app/app.js";
import type { DataCall } from "../local-app/calls.js";
import { type MadeWorld, makeWorld } from "./make-world.js";
import { type OwnFunctions, ownFunctions } from "./own-functions.js";
import type { Command } from "./own-functions-bundle.js";
import { sentNames } from "./questions.js";
import { Refused } from "./refused.js";
import type { SqlQuestion, World } from "./world.js";

export interface SampleOptions {
  /** The instant that is "now" for the data. */
  now: number;
  /** Runs the bundler. */
  run?: Command;
}

export interface SampleData {
  /** Answers the data model's questions, a page's own SQL, and the app's own functions. */
  answer: AnswerSource;
  /** What could not be made up, or only on a guess, for a person to read. */
  gaps(): string[];
  /** The app's own functions and tables, for who wants to say how many there are. */
  own: OwnFunctions;
  close(): Promise<void>;
}

/** The answer to a question that failed: the platform's own refusal, or what could not be made up. */
function failed(error: unknown, call: DataCall, world: World): Answer {
  const message = messageOf(error);
  if (error instanceof Refused) {
    return { status: error.status, json: { error: message, message, code: error.code } };
  }
  world.note(`${call.name} could not be answered: ${message.split("\n")[0]}`);
  return { status: 500, json: { error: message, message } };
}

async function fromWorld(
  { kind, name, body, headerRow }: DataCall,
  world: MadeWorld
): Promise<Answer | undefined> {
  if (kind === "semantic") {
    const rows = await world.semantic(body);
    // Only the older address keeps the names the engine gives.
    return rowsAnswer(headerRow ? rows : { ...rows, columns: sentNames(rows.columns) });
  }
  if (kind === "sql") return rowsAnswer(await world.sql(body as SqlQuestion));
  if (name === "semantic/cohort") return { status: 200, json: await world.peers(body) };
  return undefined;
}

/** Made-up data for `app`, out of its workspace's data model. The caller closes it. */
export async function sampleData(app: LocalApp, options: SampleOptions): Promise<SampleData> {
  const world = await makeWorld(app, options);
  const own = await ownFunctions(app, world, options.run);
  return {
    own,
    answer: async (call) => {
      const answered = await own.answer(call);
      if (answered) return answered;
      try {
        return await fromWorld(call, world);
      } catch (error) {
        return failed(error, call, world);
      }
    },
    gaps: () => [...world.gaps(), ...own.gaps()],
    close: async () => {
      await own.close();
      await world.close();
    }
  };
}

/**
 * A second, fresh look at what the first users say, before a person reads it.
 *
 * Another session gets the points and the very pictures they name, and decides
 * for each whether the picture shows it, and whether the app is the cause or
 * only the rows, which are made up. It did not use the app and does not know
 * which points its maker hopes for.
 */

import { askClaude, type Part, type Told } from "./claude.js";
import { type Mark, markFor } from "./marks.js";
import { exactly, list, type SaidPoint, text } from "./prompts.js";
import type { Run } from "./run.js";
import type { Step } from "./screen.js";

/** Words on one picture that show a point. */
export interface Place {
  run: Run;
  step: Step;
  mark: Mark;
  text: string;
}

/** A point with the run it is from and the places that show it. */
export interface Claim {
  /** The run and the point's place in what it said: `2.1`. */
  id: string;
  run: Run;
  point: SaidPoint;
  shown: Place[];
}

export interface Verdict {
  id: string;
  /** The picture shows what the point says. */
  on_picture: boolean;
  /** Said before the cause, so that the cause follows from it. */
  rests_on: string;
  cause: "the app" | "only the made-up rows" | "no fault";
  /** The clearest point about the same thing; its own id when that is this one. */
  same_as: string;
  /** 3: leads to a wrong decision or stops the job. 2: costs time or trust. 1: small. */
  matters: number;
  /** The one or two of its places, counted from 1, that show it best. */
  show: number[];
  headline: string;
  reason: string;
}

/** All that was said in `runs`, each point with its places looked up on the pictures. */
export function claimsOf(runs: Run[]): Claim[] {
  return runs.flatMap((run) =>
    run.account.points.map((point, index) => ({
      id: `${run.number}.${index + 1}`,
      run,
      point,
      shown: point.seen.flatMap((seen) => {
        const step = run.steps[seen.picture - 1];
        if (!step) return [];
        return [{ run, step, text: seen.text, mark: markFor(step.look.texts, seen) }];
      })
    }))
  );
}

const CHECKER = `You check what the first users of an app say about it, before the people who made the app read it. You have their words and the pictures they point at, and nothing else.

Be exact in both directions. A point that is wrong costs the reader's trust in all the others. A true one that you drop stays in front of the customer.`;

const VERDICT: Record<keyof Verdict, object> = {
  id: { type: "string" },
  on_picture: {
    type: "boolean",
    description: "the pictures show what the point says, numbers included"
  },
  rests_on: text(
    "in a few words: which columns of the rows have to hold what they hold, or what the app does or says whatever the rows are"
  ),
  cause: { type: "string", enum: ["the app", "only the made-up rows", "no fault"] },
  same_as: text(
    "the id of the clearest point about the same thing; its own id when that is this one"
  ),
  matters: {
    type: "integer",
    enum: [1, 2, 3],
    description: "3: a wrong decision, or none. 2: costs time or trust. 1: small"
  },
  show: {
    ...list({ type: "integer" }, { maxItems: 2 }),
    description:
      "the numbers of the one or two places that show it best to somebody who sees nothing else; two when they contradict each other"
  },
  headline: text(
    'what is wrong, in at most ten plain words, as you would say it to a colleague who has not seen the app: "The two pages show different totals to order"'
  ),
  reason: text("one short sentence: why it is a point for the app's makers, or why not")
};

export interface SecondLook {
  app: string;
  job: string;
  /** What failed in the app's own code. */
  faults: string[];
  /** What else got no answer, or could not be made up. */
  gaps: string[];
  /** How the rows would hang together if they were real (`madeApart`). */
  apart: string;
  model?: string;
}

const intro = ({ app, job }: SecondLook, runs: number): string =>
  `${runs === 1 ? "One AI" : `${runs} AIs, each alone,`} used the app "${app}" for the first time, with this job: ${job}

These are the pictures they point at.`;

const ROWS_ARE_MADE_UP = `The app is the real one; the rows behind it are made up. Each column was made up by itself, from its name and the thing its row is about, an amount in a usual size. What hangs together in real life does not have to here:
- a total and its parts: a profit and the sales, costs and fees beside it, a stock and its places, a count and the list it counts.
- a yes or no, a kind or a status, and what goes with it: "not loaded" beside an amount, a finished file without its lines. A yes or no that a whole month or a whole file shares in real life is no on a few of its rows here. The app picks rows and buttons by such columns: one list or total can lack a part of what another one has, and a button nobody saw can belong to another status.
- what was measured and what is planned with, a date and an age, a price in one table and a cost in another.
An amount can be absurd, a name can be a number, and a list can be empty.`;

const TASK = `Decide for every point, in this order.

1. on_picture: read the picture yourself. Does it show what the point says?
2. rests_on: what has to be so for the point to hold.
3. cause. Think of the same screen with a real customer's rows, which hang together.
   - "the app": it would still be there. The app works a number out in a way that cannot be right, contradicts itself, leaves out what the job needs, or says something nobody can understand.
   - "only the made-up rows": it would be gone. It rests on columns that were each made up by themselves, on one absurd value, or on a row the app would never write; then its own words about that row are no fault either. The same goes for two numbers of one thing that differ while no picture shows what makes them differ.
   - "no fault": the app is right and the user read it wrongly, or it is a wish for more and not a problem.
   What does happen to a real customer is not made up: a load that stops, a cost that is missing, an order that is late. What the app then does, shows or leaves unsaid is its own.
   When a point says two things, go by the one that is about the app, and put that one in the headline.
4. same_as: two points are the same when one change to the app would settle both.
5. matters, show, headline and reason. They are for somebody who has ten seconds and knows neither the app nor its codes.`;

const known = (what: string, lines: string[]): string =>
  lines.length === 0 ? "" : [what, ...lines].join("\n- ");

const pictureName = ({ run, step }: Place): string => `${run.number}-${step.n}`;

function told({ id, run, point, shown }: Claim): string {
  const places = shown.map((place, index) => {
    const there = place.mark.isThere ? "" : ", which the page did not have there at that moment";
    return `(${index + 1}) "${place.text}" on picture ${pictureName(place)}${there}`;
  });
  return `${id} (${run.viewport.name}) ${point.title}
  Says: ${point.words}
  Points at: ${places.join("; ") || "no picture"}`;
}

function givenTo(claims: Claim[], look: SecondLook): Part[] {
  const pictures = new Map<string, Buffer>();
  for (const place of claims.flatMap(({ shown }) => shown)) {
    pictures.set(pictureName(place), place.step.look.png);
  }
  const runs = new Set(claims.map(({ run }) => run)).size;
  const points = `The points:\n\n${claims.map(told).join("\n\n")}`;
  return [
    { type: "text", text: intro(look, runs) },
    ...[...pictures].flatMap(([name, png]): Part[] => [
      { type: "text", text: `Picture ${name}` },
      { type: "image", png }
    ]),
    {
      type: "text",
      text: [
        ROWS_ARE_MADE_UP,
        look.apart,
        known("What is known to be wrong or missing in these rows:", look.gaps),
        known("What failed in the app's own code, and not for want of a row:", look.faults),
        points,
        TASK
      ].join("\n\n")
    }
  ];
}

/** Hold every claim against its pictures. */
export const lookAgain = (
  claims: Claim[],
  look: SecondLook
): Promise<Told<{ verdicts: Verdict[] }>> =>
  askClaude({
    system: CHECKER,
    given: givenTo(claims, look),
    schema: exactly({ verdicts: list(exactly(VERDICT)) }),
    model: look.model,
    limitMs: 5 * 60_000
  });

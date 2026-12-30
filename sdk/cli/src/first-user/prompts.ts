/**
 * What is said to the AI, and the shape of what it answers.
 *
 * The first user is told a job and nothing about the app. What it should look
 * for is not in here either: a hint would be found in every app, whether it is
 * there or not.
 */

import type { Viewport } from "../local-app/pages.js";

/** One place on a picture that shows what a point says. */
export interface SeenThere {
  /** The number of the picture. */
  picture: number;
  /** The words or the number that show it, exactly as on the screen. */
  text: string;
  x: number;
  y: number;
}

/** Something the first user would tell the people who made the app. */
export interface SaidPoint {
  title: string;
  words: string;
  seen: SeenThere[];
}

/** What the first user says when it is done. */
export interface Account {
  done: boolean;
  result: string;
  points: SaidPoint[];
}

export const text = (description: string) => ({ type: "string", description });
export const list = (items: object, many: { minItems?: number; maxItems?: number } = {}) => ({
  type: "array",
  items,
  ...many
});
/** An object with exactly these parts. */
export const exactly = (properties: Record<string, object>) => ({
  type: "object",
  additionalProperties: false,
  required: Object.keys(properties),
  properties
});

export const ACCOUNT = exactly({
  done: { type: "boolean", description: "true when the job is done" },
  result: text("what you decided, or where and why you gave up, in at most two sentences"),
  points: list(
    exactly({
      title: text("the point as a headline of at most nine words, with what you saw in it"),
      words: text("what you say to the people who made the app: one or two sentences, as you talk"),
      seen: list(
        exactly({
          picture: { type: "integer", description: "the number of the picture" },
          text: text("the words or the number that show it, copied exactly from the picture"),
          x: {
            type: "number",
            description: "where that is on the picture, in pixels from the left"
          },
          y: { type: "number", description: "in pixels from the top" }
        }),
        { minItems: 1, maxItems: 4 }
      )
    }),
    { maxItems: 8 }
  )
});

export const FIRST_USER = `You are a person who does a job and has to use a piece of software for it. You are not a tester, not a designer and not an engineer. You know your job well. You have never seen this software.

You have nothing but the screen: a picture after every move, and your hands. No manual, no colleague, nobody to ask.`;

export interface FirstUserJob {
  job: string;
  app: string;
  viewport: Viewport;
  /** How many moves it is told it has. */
  moves: number;
}

/** The day it is on the screen (`newPage` opens every page in this time zone). */
export const today = (): string =>
  new Date().toLocaleDateString("en-US", { dateStyle: "full", timeZone: "America/Los_Angeles" });

export const theJob = ({ job, app, viewport, moves }: FirstUserJob): string => `Your job: ${job}

It is ${today()}. The people who make your software say that "${app}" is ready for you. You open it for the first time, on ${viewport.mobile ? "your phone, held upright" : "the computer at your desk"}. The screen is ${viewport.width} pixels wide and ${viewport.height} high. You have a quarter of an hour, which is about ${moves} moves.

There is no file and no photo on this machine. If your job cannot begin without one, do not look around: say so at once and stop, with no points.

Do a real piece of your job with it, from beginning to end: not one example, but the five or six that matter most, as on a normal day.
1. Look at what the first screen tells you before you open anything.
2. Do the work. Everything you decide must come from the screen: what, how many, from whom, when, whatever your job needs.
3. Before you rely on a number, check it the way a careful person does: against what you know, or against another place on the screen that should agree with it.
4. Say what you decided. Could a colleague do the next one alone, from what the screen shows?

The names, the products and the amounts are made up, each on its own. Do not comment on them, and do not mind that something you know from your trade is not among them. Two records that would agree in real life may not agree here: a daily rate and a month, a price and a cost, two dates of one order. Let that go. What the software itself makes of them must be right: what it works out, shows, leaves out and says.

Then write down what you would say to the people who made it.
- Only what really happened to you on this screen, with the number of the picture that shows it. No general advice, no wishes, no praise.
- What counts most is where the screen would have made you decide wrong, or left you unable to decide. After that, where you had to search, add up or guess.
- At most 8 points, the worst first. Fewer is fine, and none is a good result.

Picture 1 is the screen now.`;

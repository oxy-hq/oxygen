/** The two sentences of the picture. */

import type { ModelCheck } from "../check/check-model.js";
import type { Failing } from "../check/failures.js";
import { count, onlyOnce, some } from "../check/words.js";

/** The one sentence that the picture stands for. */
export function titleOf(check: ModelCheck): string {
  const { broken, willFail, unfilled, stillAsked, waiting, changed, apps } = check;
  const namesOf = (faults: readonly Failing[]): string =>
    some(onlyOnce(faults.flatMap(({ at }) => at.map(({ app }) => app.name))));
  if (broken.some(({ already }) => !already)) return "The platform will refuse this data model";
  const failing = namesOf(willFail.filter(({ already }) => !already));
  if (failing) return `${failing} will fail`;
  if (unfilled.length > 0) return `${namesOf(unfilled)} will fail until new SQL has run`;
  if (stillAsked.length > 0) return `${namesOf(stillAsked)} will fail until its new build is live`;
  const readers = onlyOnce(changed.flatMap(({ at }) => at.map(({ app }) => app.dir)));
  if (readers.length > 0) {
    const others = apps.filter(({ dir, untouched }) => untouched && readers.includes(dir)).length;
    const isOne = readers.length === 1;
    const read = `${count(readers.length, "app")} ${isOne ? "reads" : "read"} a number you changed`;
    if (others === 0) return read;
    return `${read}, and this branch does not touch ${isOne ? "it" : `${others} of them`}`;
  }
  return waiting.length > 0
    ? "Ship the data model before the app"
    : "This branch breaks no question of an app";
}

export function factsOf({ against, apps }: ModelCheck): string {
  const questions = apps.reduce((sum, app) => sum + app.questions, 0);
  return `against ${against} · ${count(apps.length, "app")}, ${count(questions, "question")}`;
}

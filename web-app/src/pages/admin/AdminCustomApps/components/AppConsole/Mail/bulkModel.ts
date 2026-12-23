import type { MailAnswer } from "@/types/appMail";
import { refusalMessage, releaseNote } from "./mailModel";

type Settled<T> = readonly PromiseSettledResult<T>[];

/** `["a", "b", "a"]` → `"2 a, 1 b"`, in the order each was first seen. */
const tally = (phrases: string[]): string => {
  const counts = new Map<string, number>();
  for (const phrase of phrases) counts.set(phrase, (counts.get(phrase) ?? 0) + 1);
  return [...counts].map(([phrase, count]) => `${count} ${phrase}`).join(", ");
};

const lowerFirst = (text: string) => text.charAt(0).toLowerCase() + text.slice(1);

const failure = (what: string, reason: unknown): string =>
  `${what}: ${lowerFirst(refusalMessage(reason, "The request failed.")).replace(/\.$/, "")}`;

/** What to say about a bulk action, and whether every message went through. */
export type BulkNote = { ok: boolean; text: string };

const note = (done: string, phrases: string[]): BulkNote => {
  const good = phrases.filter((phrase) => phrase === done);
  const rest = phrases.filter((phrase) => phrase !== done);
  return { ok: rest.length === 0, text: tally([...good, ...rest]) };
};

/** "3 released, 1 still held: sender could not be verified". */
export const bulkReleaseNote = (results: Settled<MailAnswer>): BulkNote =>
  note(
    "released",
    results.map((r) =>
      r.status === "fulfilled"
        ? lowerFirst(releaseNote(r.value).text)
        : failure("not released", r.reason)
    )
  );

/** "3 discarded, 1 not discarded: no longer held". */
export const bulkDiscardNote = (results: Settled<void>): BulkNote =>
  note(
    "discarded",
    results.map((r) =>
      r.status === "fulfilled" ? "discarded" : failure("not discarded", r.reason)
    )
  );

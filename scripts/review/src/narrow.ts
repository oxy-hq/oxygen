// The check the narrow per-pass schemas used to make.
//
// Every pass now sends one schema (schemas.ts) so they share a cached prefix, which means the
// schema can no longer require a pass to answer in its own section, nor require the fields that
// only that pass fills. This does, against the `owns` on the pass's spec.
//
// One asymmetry matters, and it is the difference between this and a plain shape check. The
// per-pass schemas were enforced by the SDK while the session was still open, so a wrong-shaped
// answer could be corrected in the same session; a null here is post-hoc and spends the pass's
// whole budget for nothing. So absence is read in whichever direction loses less: a finder that
// sent no `findings` found nothing, while a verifier that sent no `results` has not verified and
// must fall back to the finder's own severities rather than be read as confirming nothing.
//
// Beyond that it deliberately does NOT repair a bad answer. Dropping the items that fail and
// keeping the rest would turn "the verifier answered the wrong question" into "the verifier
// confirmed nothing", and a round that silently loses verdicts posts fewer findings than it found.

import { ANSWER_KEYS, type PassOwns } from "./schemas.ts";

const isRecord = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

/**
 * Narrow a pass's structured answer to `T`, or `null` when it did not answer the question it
 * was asked. `owns` undefined means any object will do (no pass does that today; it keeps the
 * function total for callers that have no section to claim).
 */
export function narrowOutput<T>(raw: unknown, owns?: PassOwns): T | null {
  if (!isRecord(raw)) return null;
  if (!owns) return raw as T;

  let out = raw;
  let section = raw[owns.key];
  if (section === undefined && owns.emptyWhenAbsent) {
    // Nothing in this section and nothing in anyone else's: the pass ran and found nothing.
    if (ANSWER_KEYS.some((k) => k !== owns.key && raw[k] !== undefined)) return null;
    out = { ...raw, [owns.key]: [] };
    section = out[owns.key];
  }
  // An empty array is a real answer -- "nothing found", "no candidate held up".
  if (!Array.isArray(section)) return null;

  if (owns.requires?.some((key) => out[key] === undefined)) return null;
  const itemRequires = owns.itemRequires;
  if (
    itemRequires &&
    section.some(
      (item) => !isRecord(item) || itemRequires.some((field) => item[field] === undefined)
    )
  )
    return null;

  return out as T;
}

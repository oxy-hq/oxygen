import type { AssumeSession } from "@/types/adminAssume";

export type SessionOutcome = { kind: "live" } | { kind: "expired" } | { kind: "ended"; at: string };

/**
 * How an assume-role session ended. `ended_at` means the staff user ended it early; no
 * `ended_at` and a past `expires_at` means it ran out; otherwise it is still open. An
 * older server sends no `ended_at`, and then an ended session reads as expired or live,
 * which is the most it can know.
 */
export const sessionOutcome = (
  session: Pick<AssumeSession, "expires_at" | "ended_at">,
  now: Date
): SessionOutcome => {
  if (session.ended_at) return { kind: "ended", at: session.ended_at };
  const expires = new Date(session.expires_at).getTime();
  return !Number.isNaN(expires) && expires <= now.getTime()
    ? { kind: "expired" }
    : { kind: "live" };
};

/** "ended early at <time>", "expired" or "live". */
export const outcomeText = (outcome: SessionOutcome): string => {
  switch (outcome.kind) {
    case "ended":
      return `ended early at ${new Date(outcome.at).toLocaleString()}`;
    case "expired":
      return "expired";
    case "live":
      return "live";
  }
};

import { isAxiosError } from "axios";
import type { MailAnswer, MailHoldReason, MailVerdicts } from "@/types/appMail";

const HOLD_REASONS: Record<MailHoldReason, string> = {
  sender_not_allowed: "Sender is not on the list",
  spam: "Marked as spam",
  dmarc: "Sender could not be verified",
  ambiguous_sender: "Names more than one sender",
  not_scanned: "Virus scan did not finish",
  rate_limited: "Too many messages this hour",
  storage_full: "App storage is full",
  paused: "Arrived while paused"
};

/** Why a message is held, in plain words. A reason a newer server adds shows as sent. */
export const holdReason = (reason: string): string =>
  HOLD_REASONS[reason as MailHoldReason] ?? reason;

const CHECKS: [keyof MailVerdicts, string][] = [
  ["dmarc", "sender"],
  ["spam", "spam"],
  ["virus", "virus"]
];

/**
 * The checks a message did not pass, for the person deciding to release it: the reason
 * names only the first. `null` when it passed them all, or none ran (a test delivery).
 */
export const failedChecks = (verdicts: MailVerdicts): string | null => {
  const failed = CHECKS.filter(([check]) => ["fail", "gray"].includes(verdicts[check]));
  return failed.length > 0 ? `Not passed: ${failed.map(([, name]) => name).join(", ")}` : null;
};

/**
 * The server's sentence about a refusal. The mail routes answer `{ error: <code>,
 * message }`, so `apiErrorMessage`, which reads `error` first, would show the code.
 */
export const refusalMessage = (err: unknown, fallback: string): string => {
  if (!isAxiosError(err)) return fallback;
  const message = (err.response?.data as { message?: unknown } | undefined)?.message;
  return typeof message === "string" && message ? message : fallback;
};

/** What a release came to, to tell the person. `released` only when it was delivered. */
export const releaseNote = (answer: MailAnswer): { released: boolean; text: string } => {
  const reason = answer.reason ? holdReason(answer.reason).toLowerCase() : "";
  const text = {
    delivered: "Released",
    held: `Still held: ${reason}`,
    dropped: `Dropped: ${answer.reason === "virus" ? "the message has a virus" : reason}`,
    paused: "The app is paused, so the message stays held",
    no_such_address: "No function takes mail here, so the message stays held",
    unreadable: "The message could not be read, so it stays held"
  }[answer.outcome];
  return { released: answer.outcome === "delivered", text };
};

/** Whether a build's functions include one that takes mail. */
export const takesMail = (functions: readonly { mail?: unknown }[] | undefined): boolean =>
  functions?.some((f) => !!f.mail) ?? false;

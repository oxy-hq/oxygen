import { isAxiosError } from "axios";
import type { AdminTone } from "@/pages/admin/components/adminTone";
import type {
  MailAnswer,
  MailHoldReason,
  MailMessage,
  MailRejectReason,
  MailState,
  MailVerdicts
} from "@/types/appMail";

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

const REJECT_REASONS: Record<MailRejectReason, string> = {
  virus: "Has a virus",
  held_full: "Too much mail is already held",
  rate_limited: "Too many messages this hour",
  unreadable: "Could not be read",
  no_function: "No function took mail then"
};

const REASONS: Record<string, string> = { ...HOLD_REASONS, ...REJECT_REASONS };

/** Why a message was held or rejected, in plain words. A reason a newer server adds shows as sent. */
export const mailReason = (reason: string): string => REASONS[reason] ?? reason;

const STATES: Record<MailState, { label: string; tone: AdminTone; why?: string }> = {
  delivered: { label: "Delivered", tone: "ok" },
  running: { label: "Running", tone: "ok" },
  failed: { label: "Failed", tone: "danger", why: "The function failed" },
  held: { label: "Held", tone: "warn" },
  rejected: { label: "Rejected", tone: "ok" },
  discarded: { label: "Discarded", tone: "muted", why: "A person discarded it" },
  expired: { label: "Expired", tone: "muted", why: "Held for 30 days, then deleted" }
};

/** What became of a message: a word, and why, for anything the function did not get. */
export const messageState = (
  message: Pick<MailMessage, "state" | "reason">
): { label: string; tone: AdminTone; why: string | null } => {
  const state = STATES[message.state] ?? { label: message.state, tone: "ok" as const };
  const why = message.reason ? mailReason(message.reason) : (state.why ?? null);
  return { label: state.label, tone: state.tone, why };
};

const CHECKS: [keyof MailVerdicts, string][] = [
  ["dmarc", "Sender"],
  ["spf", "SPF"],
  ["dkim", "DKIM"],
  ["spam", "Spam"],
  ["virus", "Virus"]
];

/** Each check on a message and how it went. An unclear answer is not a pass. */
export const mailChecks = (verdicts: MailVerdicts) =>
  CHECKS.map(([id, label]) => {
    const verdict = verdicts[id];
    if (verdict === "pass") return { id, label, result: "passed", bad: false };
    if (verdict === "not_checked") return { id, label, result: "not checked", bad: false };
    return { id, label, result: "not passed", bad: true };
  });

const BLOCKED: Record<string, string> = {
  blocked_type: "Not given to the app: it is a program",
  archive_too_large: "Not given to the app: the archive is too large",
  too_large: "Not given to the app: the file is too large",
  too_many: "Not given to the app: the message has too many files",
  not_scanned: "Not given to the app: the virus scan did not pass"
};

/** Why a file cannot be downloaded, in plain words. */
export const blockedReason = (code: string): string =>
  BLOCKED[code] ?? `Not given to the app: ${code}`;

export const NO_SUBJECT = "(no subject)";

/** `*@vendor.com` for `ap@vendor.com`; `null` when the address has no domain. */
export const domainPattern = (address: string): string | null => {
  const domain = address.slice(address.lastIndexOf("@") + 1).trim();
  return address.includes("@") && domain ? `*@${domain}` : null;
};

/** Refusals a person meets when a message moved on under them. The server's own name its id. */
const REFUSED: Record<string, string> = {
  not_held: "No longer held.",
  not_failed: "It has not failed.",
  not_kept: "The message is no longer kept.",
  unknown_message: "There is no such message."
};

/**
 * Why the server refused, in a sentence: ours for a code we know, else its own. The mail
 * routes answer `{ error: <code>, message }`, so `apiErrorMessage`, which reads `error`
 * first, would show the code.
 */
export const refusalMessage = (err: unknown, fallback: string): string => {
  if (!isAxiosError(err)) return fallback;
  const { error, message } = (err.response?.data ?? {}) as { error?: unknown; message?: unknown };
  const known = typeof error === "string" ? REFUSED[error] : undefined;
  return known ?? (typeof message === "string" && message ? message : fallback);
};

const DOWNLOAD_REFUSED: Record<number, string> = {
  403: "This file is blocked.",
  404: "The message was not found.",
  409: "The message is no longer kept."
};

/** Why a download was refused. By status: the answer to a download is bytes, its error too. */
export const downloadRefusal = (err: unknown): string =>
  (isAxiosError(err) && DOWNLOAD_REFUSED[err.response?.status ?? 0]) ||
  "Couldn't download the file.";

const reasonInText = (answer: MailAnswer): string => {
  const words = answer.reason ? mailReason(answer.reason) : "";
  return words.charAt(0).toLowerCase() + words.slice(1);
};

/** What a release came to, to tell the person. `released` only when it was delivered. */
export const releaseNote = (answer: MailAnswer): { released: boolean; text: string } => {
  const text = {
    delivered: "Released",
    held: `Still held: ${reasonInText(answer)}`,
    dropped: `Dropped: ${reasonInText(answer)}`,
    paused: "Still held: the app is paused",
    no_such_address: "Still held: no function takes mail here",
    unreadable: "Still held: the message could not be read",
    duplicate: "Already delivered"
  }[answer.outcome];
  return { released: answer.outcome === "delivered", text };
};

/** What handing a message to the app came to: a test, or a second run. */
export const deliveryNote = (answer: MailAnswer, receiver: string | null): string =>
  ({
    delivered: `Delivered. ${receiver ?? "The function"} is running.`,
    held: `Held: ${reasonInText(answer)}.`,
    dropped: `Rejected: ${reasonInText(answer)}.`,
    paused: "Not delivered: the app is paused.",
    no_such_address: "Not delivered: no function takes mail here.",
    unreadable: "Rejected: the message could not be read.",
    duplicate: "Not delivered: the same message was already sent."
  })[answer.outcome];

/** Whether a build's functions include one that takes mail. */
export const takesMail = (functions: readonly { mail?: unknown }[] | undefined): boolean =>
  functions?.some((f) => !!f.mail) ?? false;

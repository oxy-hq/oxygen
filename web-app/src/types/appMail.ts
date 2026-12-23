/** An app's inbound mail in one environment, as `/customer-apps/{id}/mail` answers it. */

/** A sender a person added for this environment: an address or `*@domain`. */
export interface MailSender {
  id: string;
  pattern: string;
  added_by: string;
  added_at: string;
}

export interface MailInfo {
  /** `null` when this deployment does not receive mail. */
  address: string | null;
  /** The function that takes the mail, in the build the environment serves. */
  function: string | null;
  /** The manifest's `mail.allowFrom`: changed by publishing. */
  allow_from: string[];
  added_senders: MailSender[];
}

export type MailHoldReason =
  | "spam"
  | "dmarc"
  | "sender_not_allowed"
  | "ambiguous_sender"
  | "not_scanned"
  | "rate_limited"
  | "storage_full"
  | "paused";

/** Why a message was turned away at the door. It was not kept. */
export type MailRejectReason =
  "virus" | "held_full" | "rate_limited" | "unreadable" | "no_function";

export type MailVerdict = "pass" | "fail" | "gray" | "not_checked";

/** What the receiving service said about a message. */
export type MailVerdicts = Record<"spf" | "dkim" | "dmarc" | "spam" | "virus", MailVerdict>;

export interface HeldMail {
  id: string;
  from: string | null;
  from_name: string | null;
  subject: string;
  received_at: string;
  reason: MailHoldReason;
  verdicts: MailVerdicts;
  to: string;
  test: boolean;
  size: number;
  attachment_count: number;
}

/** What a release, a test message or a second run came to. */
export interface MailAnswer {
  id: string | null;
  outcome:
    | "delivered"
    | "held"
    | "dropped"
    | "paused"
    | "no_such_address"
    | "unreadable"
    | "duplicate";
  reason?: string;
  run_id?: string;
}

/** What a release allows beside delivering the message. */
export type MailAllow = "sender" | "domain";

/** Where a message ended up. `running` was handed to the function, which has not finished. */
export type MailState =
  "delivered" | "running" | "failed" | "held" | "rejected" | "discarded" | "expired";

/** What the list can be narrowed to. `delivered` includes `running`. */
export type MailStateFilter = "held" | "failed" | "rejected" | "delivered";

/** One message the app was sent, whatever became of it. */
export interface MailMessage {
  id: string;
  from: string | null;
  from_name: string | null;
  subject: string;
  received_at: string;
  state: MailState;
  reason: string | null;
  test: boolean;
  size: number;
  attachment_count: number;
  run_id: string | null;
}

export interface MailSearch {
  state?: MailStateFilter;
  q?: string;
}

export interface MailPageOfMessages {
  messages: MailMessage[];
  /** Where to go on. Non-null with no messages means the server stopped looking, not the end. */
  next: string | null;
  /** How far back this page looked. */
  searched_to: string | null;
}

export interface MailAttachment {
  n: number;
  name: string;
  content_type: string;
  size: number;
  /** Why the file is not handed out, or `null` when it is. */
  blocked: string | null;
}

/** One run of the function with this message. */
export interface MailRun {
  run_id: string;
  status: "queued" | "running" | "done" | "failed" | "cancelled" | "timed_out";
  /** While queued or running after the first try, the error of the try before. */
  error: string | null;
  started_at: string;
  attempt: number;
  attempts: number;
}

export interface MailMessageDetail extends MailMessage {
  to: string;
  verdicts: MailVerdicts;
  function: string | null;
  /** Whether the message itself is still stored. */
  kept: boolean;
  text: string | null;
  text_cut: boolean;
  attachments: MailAttachment[];
  /** Newest first. */
  runs: MailRun[];
}

export type MailCountsWindow = Record<"received" | "held" | "rejected" | "failed", number>;

export interface MailCounts {
  day: MailCountsWindow;
  week: MailCountsWindow;
  /** There were too many to count: every number is "at least". */
  capped: boolean;
}

/** What to know before allowing a sender. Never a refusal. */
export interface MailSenderCheck {
  warning: { code: string; message: string } | null;
}

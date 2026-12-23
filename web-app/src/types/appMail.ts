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

/** What a release came to. */
export interface MailAnswer {
  id: string | null;
  outcome: "delivered" | "held" | "dropped" | "paused" | "no_such_address" | "unreadable";
  reason?: string;
  run_id?: string;
}

/** What a release allows beside delivering the message. */
export type MailAllow = "sender" | "domain";

// Inbound mail, as an Oxy Function receives it: the run input of a function
// whose `oxy-app.json` entry declares `mail`, and the `ctx.mail` member.
//
// The message is handed over as storage keys, never as content: read each body
// and attachment with `ctx.storage.get(key)` (the function declares
// `storage.read`). The input is the run's body, so `await req.json()` gives an
// {@link OxyMailInput}; {@link mailFromRequest} is the safe way to read it.
//
// Import it from `@oxy-hq/sdk/mail`, never a runtime value from the `@oxy-hq/sdk` root: the root
// pulls in React, which throws `process is not defined` in the function isolate.
//
// ```ts
// import { mailFromRequest } from "@oxy-hq/sdk/mail";
//
// export default async function receive(req: OxyFunctionRequest, ctx: OxyFunctionContext) {
//   const mail = mailFromRequest(req);
//   if (!mail) return Response.json({ ok: false, reason: "not a mail run" });
//   for (const file of mail.attachments) await ctx.storage.get(file.key);
//   return Response.json({ ok: true, from: mail.from });
// }
// ```

/** One stored part of a message: its storage key and size in bytes. */
export interface OxyMailPart {
  /** Key in the app's storage for this environment, read with `ctx.storage.get`. */
  key: string;
  size: number;
}

/** A stored attachment. */
export interface OxyMailAttachment extends OxyMailPart {
  /** The file name the sender gave it. */
  name: string;
  contentType: string;
}

/** An attachment the platform did not store. */
export interface OxyMailSkipped {
  name: string;
  contentType: string;
  size: number;
  /**
   * Why it was left out: `"too_large"` when it exceeds the storage object limit
   * (6 MiB), `"too_many"` for every attachment after the 50th a message carries,
   * `"blocked_type"` for a program (an `.exe`, a script, or a zip holding one), and
   * `"archive_too_large"` for an archive that says it expands past 200 MiB.
   */
  reason: string;
}

/** What a receiver said about a message. `not_checked`: no receiver ran (a test delivery). */
export type OxyMailVerdict = "pass" | "fail" | "gray" | "not_checked";

/** The receiver's verdicts on one message. */
export interface OxyMailVerdicts {
  spf: OxyMailVerdict;
  dkim: OxyMailVerdict;
  dmarc: OxyMailVerdict;
  spam: OxyMailVerdict;
  virus: OxyMailVerdict;
}

/** One inbound message. Ids, keys, names, types and sizes: no message content. */
export interface OxyInboundMail {
  /** `m_…`: sortable, and the same for one message however often it is delivered. */
  id: string;
  /** The address it was sent to (the app's own address in this environment). */
  to: string;
  /** The sender's address, lower-case; `null` for a message with no From that a person released. */
  from: string | null;
  fromName: string | null;
  /** Cut to 300 characters. */
  subject: string;
  /** ISO 8601 UTC. */
  receivedAt: string;
  /** The plain-text body, or `null` when the message has none. */
  text: OxyMailPart | null;
  /** The HTML body, or `null` when the message has none. */
  html: OxyMailPart | null;
  attachments: OxyMailAttachment[];
  skipped: OxyMailSkipped[];
  verdicts: OxyMailVerdicts;
  /**
   * A machine sent it: an out-of-office, a bounce, a mailing list. Never answer such a
   * message, or two robots mail each other forever. Absent when the server predates it.
   */
  autoSubmitted?: boolean;
  /** `true` for a delivery made with `oxyc mail deliver`. */
  test: boolean;
  /** The user id of the person who released a held message; otherwise `null`. */
  releasedBy: string | null;
}

/** The body of a mail-triggered run. */
export interface OxyMailInput {
  _trigger: "mail";
  mail: OxyInboundMail;
}

/**
 * `ctx.mail`: the app's own address in this environment. Optional, as
 * `ctx.platform` is: absent on a deployment with no mail domain, and on a
 * server older than December 2026.
 */
export interface OxyMailContext {
  address: string;
}

/**
 * The inbound message of a mail-triggered run, or `null` for any other run.
 * Never throws: a body that is not JSON, or not a mail input, is `null`.
 */
export function mailFromRequest(req: { body: string }): OxyInboundMail | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(req.body);
  } catch {
    return null;
  }
  if (typeof parsed !== "object" || parsed === null) return null;
  const input = parsed as { _trigger?: unknown; mail?: unknown };
  const mail = input.mail;
  if (input._trigger !== "mail" || typeof mail !== "object" || mail === null) return null;
  return Array.isArray(mail) ? null : (mail as OxyInboundMail);
}

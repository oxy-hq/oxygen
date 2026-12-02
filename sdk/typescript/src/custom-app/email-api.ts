// `ctx.email`'s surface, out of `function-context.ts`.

/**
 * Input to `ctx.email.send`. Platform-injected: the sender mailbox (`from`) is
 * platform-controlled and **not** an accepted field — passing it is a typed
 * error. Provide `html` and/or `text` as the body (render a template to HTML
 * with `render` from `@oxy-hq/sdk/email`).
 */
export interface EmailSendInput {
  /** Recipient address(es). Required. */
  to: string | string[];
  /** CC address(es). */
  cc?: string | string[];
  /** BCC address(es). */
  bcc?: string | string[];
  /** Reply-To address — the only sender-identity field an author may set. */
  replyTo?: string;
  /** Subject line. Required. */
  subject: string;
  /** HTML body. Provide at least one of `html` / `text`. */
  html?: string;
  /** Plain-text body. Provide at least one of `html` / `text`. */
  text?: string;
  /**
   * Optional idempotency key (≤256 chars). A second send with the same key, in
   * the same app and environment, sends nothing and resolves to the first
   * send's `messageId` with `deduplicated: true` — so a retried background run
   * does not mail the same person twice. A send that fails releases its key,
   * so the retry that follows can send. Make it name the thing being sent
   * (`receiving:${id}:r${rev}`), never a constant.
   */
  idempotencyKey?: string;
  /**
   * Files to attach. Max 20 per send, and **10 MiB decoded in total** — SES
   * caps a whole message near 40 MB, so for anything larger store the file with
   * {@link OxyStorageApi} and email a presigned link instead of inlining it.
   *
   * `content` is base64 by default; for generated text set
   * `encoding: "utf8"` and attach the string as-is.
   */
  attachments?: EmailAttachment[];
}

/** One attachment on {@link EmailSendInput}. */
export interface EmailAttachment {
  /** Filename shown to the recipient. Required; path separators are stripped. */
  filename: string;
  /**
   * File contents, interpreted per {@link EmailAttachment.encoding} — base64 by
   * default, which is the only way binary crosses the isolate boundary.
   */
  content: string;
  /**
   * How `content` is encoded. Defaults to `"base64"`.
   *
   * Use `"utf8"` to attach text the function just generated (CSV, JSON, HTML)
   * — it needs no encoder and is byte-exact for non-ASCII. `btoa` is the wrong
   * tool there: it encodes U+0080..U+00FF as *Latin1*, so accented text comes
   * out as mojibake rather than as an error. For binary, take base64 straight
   * from the source — `ctx.storage.get(key, { encoding: "base64" })` or
   * `ctx.fetch(url, { encoding: "base64" })` — or {@link bytesToBase64} for a
   * `Uint8Array` you built yourself.
   */
  encoding?: "base64" | "utf8";
  /** MIME type; defaults to `application/octet-stream`. */
  contentType?: string;
  /** Render inline (e.g. an image referenced as `cid:<contentId>`) instead of as a download. */
  inline?: boolean;
  /** Content-ID for an inline part, referenced from the HTML body as `cid:<contentId>`. */
  contentId?: string;
}

/** Result of a successful `ctx.email.send`. */
export interface EmailSendResult {
  /**
   * Provider (SES) message id of the sent message — or, when
   * `deduplicated`, of the earlier send with the same key (empty while that
   * send is still in flight).
   */
  messageId: string;
  /** An earlier send with the same `idempotencyKey` answered; nothing was sent. */
  deduplicated?: boolean;
  /**
   * Outside production only: the environment that redirected the message
   * (`"staging"`). Absent in production, which sends to the recipients named.
   */
  environment?: string;
  /**
   * Outside production only: who the message actually reached — the verified
   * human caller alone, who also receives replies. With no such caller (a
   * system run) the send is refused rather than delivered to anyone else.
   */
  deliveredTo?: string[];
  /**
   * Outside production only: the `to` / `cc` / `bcc` the call named and did
   * not reach.
   */
  ignoredRecipients?: { to: string[]; cc: string[]; bcc: string[] };
}

/** `ctx.email` — send email (gated by the `email.send` capability). */
export interface OxyEmailApi {
  send(input: EmailSendInput): Promise<EmailSendResult>;
}

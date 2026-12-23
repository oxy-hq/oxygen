// A mail-triggered run's request, for a function's unit test: the body the
// platform queues for an inbound message (`OxyMailInput`), without a deployment.
// Pair it with `createTestContext(manifest, { function, mailAddress })` and seed
// the keys it names in `state.storage`.

import type { OxyFunctionRequest } from "../custom-app/function-context";
import type { OxyInboundMail } from "../custom-app/mail";

const NOT_CHECKED = "not_checked" as const;

/**
 * An `OxyFunctionRequest` for a mail run. Anything the test leaves out is a
 * plain test delivery: no bodies, no attachments, verdicts `not_checked`.
 */
export function createMailRequest(mail: Partial<OxyInboundMail> = {}): OxyFunctionRequest {
  const full: OxyInboundMail = {
    id: "m_TEST000000000000000000000",
    to: "org--app@in.example.test",
    from: "sender@example.test",
    fromName: null,
    subject: "",
    receivedAt: "2026-01-01T00:00:00Z",
    text: null,
    html: null,
    attachments: [],
    skipped: [],
    verdicts: {
      spf: NOT_CHECKED,
      dkim: NOT_CHECKED,
      dmarc: NOT_CHECKED,
      spam: NOT_CHECKED,
      virus: NOT_CHECKED
    },
    autoSubmitted: false,
    test: true,
    releasedBy: null,
    ...mail
  };
  return {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ _trigger: "mail", mail: full })
  };
}

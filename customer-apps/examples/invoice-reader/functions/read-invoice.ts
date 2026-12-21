// read-invoice: an Oxy Function that reads a supplier invoice, given as text or as
// a PDF or picture stored in the app's storage, and returns its fields, flagging
// anything a person should check.
//
// The model call is `ctx.llm.complete`. The host makes it with the workspace's
// own model, so this app holds no provider SDK and no key. The manifest entry
// carries `"llm": { "enabled": true }`; without it the call throws
// `LlmCapabilityMissing`. A stored file is named by its key and read by the host, so its
// bytes never enter this function; that needs `"storage": { "read": true }` too.
//
// POST body: { "text": "<the invoice as text>" } or { "storageKey": "<the full key of a PDF or picture in storage>" }
// Reply:     { status: "read" | "needs_review", invoice?, reasons, model, usage }

import type {
  LlmContentBlock,
  LlmUsage,
  OxyFunctionContext,
  OxyFunctionRequest
} from "@oxy-hq/sdk";

interface LineItem {
  description: string;
  quantity: number;
  unitPrice: number;
  amount: number;
}

interface Invoice {
  vendor?: string;
  invoiceNumber?: string;
  invoiceDate?: string;
  currency?: string;
  total?: number;
  lineItems?: LineItem[];
}

const SYSTEM =
  "You read supplier invoices. Return only what the invoice says. " +
  "Leave a field out when the invoice does not state it. Never guess a number. " +
  "Dates are ISO (YYYY-MM-DD). Currency is a three-letter code.";

const SCHEMA = {
  type: "object",
  properties: {
    vendor: { type: "string" },
    invoiceNumber: { type: "string" },
    invoiceDate: { type: "string", description: "ISO date, YYYY-MM-DD" },
    currency: { type: "string", description: "Three-letter code, such as USD" },
    total: { type: "number" },
    lineItems: {
      type: "array",
      items: {
        type: "object",
        properties: {
          description: { type: "string" },
          quantity: { type: "number" },
          unitPrice: { type: "number" },
          amount: { type: "number" }
        },
        required: ["description", "quantity", "unitPrice", "amount"]
      }
    }
  },
  required: ["vendor", "invoiceNumber", "invoiceDate", "currency", "total", "lineItems"]
};

const cents = (n: number) => Math.round(n * 100);

/** What a person should check, empty when the invoice reads cleanly. */
function problems(invoice: Invoice): string[] {
  const reasons: string[] = [];
  const missing: string[] = ["vendor", "invoiceNumber", "invoiceDate", "currency", "total"].filter(
    (k) => [undefined, null, ""].includes(invoice[k as keyof Invoice] as never)
  );
  if (!invoice.lineItems?.length) missing.push("lineItems");
  if (missing.length) reasons.push(`Missing: ${missing.join(", ")}.`);

  if (typeof invoice.total === "number" && invoice.lineItems?.length) {
    const sum = invoice.lineItems.reduce((s, l) => s + cents(l.amount), 0);
    if (Math.abs(sum - cents(invoice.total)) > 1) {
      reasons.push(
        `The line amounts add up to ${(sum / 100).toFixed(2)}, but the total is ${invoice.total.toFixed(2)}.`
      );
    }
  }
  return reasons;
}

/** Why there is no `json`: say it from `stopReason`, not from a guess. */
function whyNoJson(stopReason: string): string {
  return stopReason === "max_tokens"
    ? "The answer was cut off before it finished, so nothing was read."
    : `The answer was not valid JSON (the model stopped with ${stopReason}).`;
}

const PICTURE = /\.(png|jpe?g|gif|webp)$/i;

/** The model's input for a stored file: a picture block or a document block by its name. The
 * host checks the bytes, so a `.pdf` that is not a PDF is refused (`LlmBadRequest`). */
function fileBlock(storageKey: string): LlmContentBlock {
  return PICTURE.test(storageKey)
    ? { type: "image", storageKey }
    : { type: "document", storageKey, title: storageKey.split("/").pop() };
}

export default async function readInvoice(
  req: OxyFunctionRequest,
  ctx: OxyFunctionContext
): Promise<Response> {
  const { text, storageKey } = JSON.parse(req.body || "{}") as {
    text?: unknown;
    storageKey?: unknown;
  };
  const stored = typeof storageKey === "string" && storageKey.trim() ? storageKey.trim() : null;
  if (!stored && (typeof text !== "string" || !text.trim())) {
    return Response.json(
      { error: "text or storageKey is required: paste the invoice, or name a stored file." },
      { status: 400 }
    );
  }
  const content: LlmContentBlock[] = stored
    ? [fileBlock(stored), { type: "text", text: "Read this invoice." }]
    : [{ type: "text", text: text as string }];

  let out;
  try {
    out = await ctx.llm.complete<Invoice>({
      system: SYSTEM,
      content,
      schema: SCHEMA
    });
  } catch (err) {
    // An admin paused this app's model calls: say so plainly. Every other Llm*
    // error (LlmCallLimit, LlmFailed, LlmUnavailable, ...) propagates.
    const message = String((err as Error).message);
    // A missing or wrong file is the caller's to fix: say so rather than fail the function.
    if (message.includes("LlmBadRequest")) {
      return Response.json({ error: message.replace(/^.*LlmBadRequest: /, "") }, { status: 400 });
    }
    if (message.includes("LlmAttachmentNotSupported")) {
      return Response.json(
        { error: "This workspace's model cannot read that kind of file: send the text instead." },
        { status: 422 }
      );
    }
    if (message.includes("LlmPaused")) {
      return Response.json(
        { error: "Reading invoices is paused: an admin has paused this app's model calls." },
        { status: 503 }
      );
    }
    throw err;
  }

  const reasons = out.json ? problems(out.json) : [whyNoJson(out.stopReason)];
  const reply: {
    status: "read" | "needs_review";
    invoice?: Invoice;
    reasons: string[];
    model: string;
    usage: LlmUsage;
  } = {
    status: reasons.length ? "needs_review" : "read",
    invoice: out.json,
    reasons,
    model: out.model,
    usage: out.usage
  };
  return Response.json(reply);
}

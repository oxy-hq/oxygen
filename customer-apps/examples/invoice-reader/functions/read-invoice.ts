// read-invoice: an Oxy Function that reads a supplier invoice given as text and
// returns its fields, flagging anything a person should check.
//
// The model call is `ctx.llm.complete`. The host makes it with the workspace's
// own model, so this app holds no provider SDK and no key. The manifest entry
// carries `"llm": { "enabled": true }`; without it the call throws
// `LlmCapabilityMissing`.
//
// POST body: { "text": "<the invoice as text>" }
// Reply:     { status: "read" | "needs_review", invoice?, reasons, model, usage }

import type { LlmUsage, OxyFunctionContext, OxyFunctionRequest } from "@oxy-hq/sdk";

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

export default async function readInvoice(
  req: OxyFunctionRequest,
  ctx: OxyFunctionContext
): Promise<Response> {
  const { text } = JSON.parse(req.body || "{}") as { text?: unknown };
  if (typeof text !== "string" || !text.trim()) {
    return Response.json({ error: "text is required: paste the invoice." }, { status: 400 });
  }

  let out;
  try {
    out = await ctx.llm.complete<Invoice>({
      system: SYSTEM,
      content: [{ type: "text", text }],
      schema: SCHEMA
    });
  } catch (err) {
    // An admin paused this app's model calls: say so plainly. Every other Llm*
    // error (LlmCallLimit, LlmFailed, LlmUnavailable, ...) propagates.
    if (String((err as Error).message).includes("LlmPaused")) {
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

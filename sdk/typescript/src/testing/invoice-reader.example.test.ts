// The invoice-reader example (customer-apps/examples/invoice-reader) against the
// testing context's `llm` option. It lives here because the example has no
// package of its own: this is the harness the repo already runs (`vitest run`
// in sdk/typescript), and the testing context is the thing the function runs
// against. The function is loaded by a computed path so this package's tsc
// (rootDir src) does not pull the example into its program.

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it, vi } from "vitest";
import type { LlmCompleteRequest, LlmCompleteResult } from "../custom-app/function-context";
import { createTestContext } from "./context";

const EXAMPLE = new URL("../../../../customer-apps/examples/invoice-reader/", import.meta.url);
const read = (rel: string) => readFileSync(new URL(rel, EXAMPLE), "utf8");
const manifest = JSON.parse(read("oxy-app.json"));
const clean = read("samples/clean.txt");
const mismatch = read("samples/mismatch.txt");

type Handler = (
  req: { method: string; headers: Record<string, string>; body: string },
  ctx: unknown
) => Promise<Response>;
const loaded = (await import(
  /* @vite-ignore */ fileURLToPath(new URL("functions/read-invoice.ts", EXAMPLE))
)) as { default: Handler };
const readInvoice = loaded.default;

const usage = { inputTokens: 410, outputTokens: 120, cacheReadTokens: 0, cacheWriteTokens: 0 };
const answer = (json: unknown, over: Partial<LlmCompleteResult> = {}): LlmCompleteResult => ({
  text: JSON.stringify(json),
  json,
  model: "claude-sonnet",
  stopReason: "end_turn",
  usage,
  ...over
});

const GOOD = {
  vendor: "Harbor Foods Ltd",
  invoiceNumber: "HF-2291",
  invoiceDate: "2026-11-30",
  currency: "USD",
  total: 320,
  lineItems: [
    { description: "Arabica beans, 5 kg", quantity: 4, unitPrice: 62.5, amount: 250 },
    { description: "Oat milk, case of 12", quantity: 2, unitPrice: 28, amount: 56 },
    { description: "Delivery", quantity: 1, unitPrice: 14, amount: 14 }
  ]
};

// The key the host gives a pathname: a function is handed full silo keys, never a pathname.
const key = (pathname: string) =>
  createTestContext(manifest, { function: "read-invoice" }).storageKey(pathname);

async function callWith(
  body: Record<string, unknown>,
  llm: (r: LlmCompleteRequest) => LlmCompleteResult | Promise<LlmCompleteResult>,
  m = manifest,
  stored: Record<string, { body: string; contentType: string }> = {}
) {
  const t = createTestContext(m, { function: "read-invoice", llm });
  for (const [pathname, file] of Object.entries(stored)) {
    // As if an upload had stored it (this function only reads storage, so no `put`).
    const full = t.storageKey(pathname);
    t.state.storage.set(full, {
      key: full,
      body: file.body,
      contentType: file.contentType,
      size: Buffer.from(file.body, "base64").length,
      lastModified: new Date().toISOString()
    });
  }
  const res = await readInvoice({ method: "POST", headers: {}, body: JSON.stringify(body) }, t.ctx);
  return { res, t };
}

const call = (
  text: unknown,
  llm: (r: LlmCompleteRequest) => LlmCompleteResult | Promise<LlmCompleteResult>,
  m = manifest
) => callWith({ text }, llm, m);

describe("invoice-reader / read-invoice", () => {
  it("returns the fields of a clean invoice, with the usage passed through", async () => {
    const llm = vi.fn((_r: LlmCompleteRequest) => answer(GOOD));
    const { res, t } = await call(clean, llm);
    expect(await res.json()).toEqual({
      status: "read",
      invoice: GOOD,
      reasons: [],
      model: "claude-sonnet",
      usage
    });
    // One call, with the invoice as the one text block and a schema.
    expect(llm).toHaveBeenCalledTimes(1);
    const sent = llm.mock.calls[0]?.[0] as LlmCompleteRequest;
    expect(sent.content).toEqual([{ type: "text", text: clean }]);
    expect(sent.schema).toBeDefined();
    expect(t.callsTo("llm.complete")).toHaveLength(1);
  });

  it("needs review when the answer was cut at maxTokens, and says why", async () => {
    const { res } = await call(clean, () => ({
      text: '{"vendor":"Harbor Fo',
      model: "claude-sonnet",
      stopReason: "max_tokens",
      usage
    }));
    const body = await res.json();
    expect(body.status).toBe("needs_review");
    expect(body.invoice).toBeUndefined();
    expect(body.reasons).toEqual([
      "The answer was cut off before it finished, so nothing was read."
    ]);
  });

  it("needs review when the lines do not add up to the total", async () => {
    const off = { ...GOOD, total: 321.5 };
    const { res } = await call(mismatch, () => answer(off));
    const body = await res.json();
    expect(body.status).toBe("needs_review");
    expect(body.invoice).toEqual(off);
    expect(body.reasons).toEqual(["The line amounts add up to 320.00, but the total is 321.50."]);
  });

  it("accepts a one cent difference and flags two", async () => {
    expect(
      (await (await call(clean, () => answer({ ...GOOD, total: 320.01 }))).res.json()).status
    ).toBe("read");
    expect(
      (await (await call(clean, () => answer({ ...GOOD, total: 320.02 }))).res.json()).status
    ).toBe("needs_review");
  });

  it("needs review when a required field is missing", async () => {
    const { invoiceNumber: _drop, ...rest } = GOOD;
    const { res } = await call(clean, () => answer(rest));
    const body = await res.json();
    expect(body.status).toBe("needs_review");
    expect(body.reasons).toEqual(["Missing: invoiceNumber."]);
  });

  it("rejects empty input without calling the model", async () => {
    const llm = vi.fn(() => answer(GOOD));
    for (const text of ["", "   \n", undefined]) {
      const { res, t } = await call(text, llm);
      expect(res.status).toBe(400);
      expect(t.callsTo("llm.complete")).toHaveLength(0);
    }
    expect(llm).not.toHaveBeenCalled();
  });

  it("turns LlmPaused into a message for the person using the app", async () => {
    const { res } = await call(clean, () => {
      throw new Error("LlmPaused: an admin paused model calls for this app");
    });
    expect(res.status).toBe(503);
    expect((await res.json()).error).toMatch(/paused: an admin has paused this app's model calls/);
  });

  it("lets other Llm errors propagate", async () => {
    await expect(
      call(clean, () => {
        throw new Error("LlmFailed: the model call failed (rate_limit)");
      })
    ).rejects.toThrow(/LlmFailed/);
  });

  it("throws LlmCapabilityMissing when the manifest does not grant llm.enabled", async () => {
    const llm = vi.fn(() => answer(GOOD));
    const bare = { ...manifest, functions: { "read-invoice": { route: true } } };
    await expect(call(clean, llm, bare)).rejects.toThrow(/LlmCapabilityMissing/);
    expect(llm).not.toHaveBeenCalled();
  });

  describe("a stored file", () => {
    const pdf = {
      body: Buffer.from("%PDF-1.7 hf").toString("base64"),
      contentType: "application/pdf"
    };
    const png = {
      body: Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 9]).toString("base64"),
      contentType: "image/png"
    };

    it("sends a PDF as a document block and a picture as an image block, then the words", async () => {
      const llm = vi.fn((_r: LlmCompleteRequest) => answer(GOOD));
      const files = { "invoices/hf-2291.pdf": pdf, "invoices/scan.PNG": png };
      const first = await callWith(
        { storageKey: key("invoices/hf-2291.pdf") },
        llm,
        manifest,
        files
      );
      expect((await first.res.json()).status).toBe("read");
      await callWith({ storageKey: key("invoices/scan.PNG") }, llm, manifest, files);
      const [pdfCall, imageCall] = llm.mock.calls.map((c) => c[0] as LlmCompleteRequest);
      expect(pdfCall?.content).toEqual([
        { type: "document", storageKey: key("invoices/hf-2291.pdf"), title: "hf-2291.pdf" },
        { type: "text", text: "Read this invoice." }
      ]);
      expect(imageCall?.content[0]).toEqual({
        type: "image",
        storageKey: key("invoices/scan.PNG")
      });
    });

    it("answers 400 in the host's words for a key that holds nothing, or the wrong bytes", async () => {
      const llm = vi.fn(() => answer(GOOD));
      const none = await callWith({ storageKey: key("invoices/none.pdf") }, llm);
      expect(none.res.status).toBe(400);
      expect((await none.res.json()).error).toBe(`no stored object at ${key("invoices/none.pdf")}`);
      const wrong = await callWith({ storageKey: key("invoices/a.pdf") }, llm, manifest, {
        "invoices/a.pdf": png
      });
      expect(wrong.res.status).toBe(400);
      expect((await wrong.res.json()).error).toContain("must be a PDF");
      expect(llm).not.toHaveBeenCalled();
    });

    it("answers 400 in storage's words for a short key: the model never sees a pathname", async () => {
      const llm = vi.fn(() => answer(GOOD));
      const short = await callWith({ storageKey: "invoices/hf-2291.pdf" }, llm, manifest, {
        "invoices/hf-2291.pdf": pdf
      });
      expect(short.res.status).toBe(400);
      expect((await short.res.json()).error).toBe(
        "storage access denied: key 'invoices/hf-2291.pdf' is outside this app's storage"
      );
      expect(llm).not.toHaveBeenCalled();
    });

    it("answers 422 when the workspace's model reads no PDFs", async () => {
      const { res } = await callWith(
        { storageKey: key("invoices/a.pdf") },
        () => {
          throw new Error("LlmAttachmentNotSupported: the workspace's model does not read PDFs");
        },
        manifest,
        { "invoices/a.pdf": pdf }
      );
      expect(res.status).toBe(422);
    });

    it("throws StorageCapabilityMissing when the function cannot read storage", async () => {
      const bare = {
        ...manifest,
        functions: { "read-invoice": { route: true, llm: { enabled: true } } }
      };
      await expect(
        callWith({ storageKey: key("invoices/a.pdf") }, () => answer(GOOD), bare)
      ).rejects.toThrow(/StorageCapabilityMissing/);
    });
  });
});

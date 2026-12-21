// `ctx.llm.complete` on the testing context: the gate refuses in the host's
// words, the answer comes from the `llm` option, and the host's 20-call cap
// holds. Beside `context.test.ts`, which keeps the other host ops.

import { describe, expect, it } from "vitest";
import { createTestContext } from "./context";
import { REFUSALS } from "./host-contract";
import { HOST_ERROR_NAME } from "./host-error";

async function refusal(call: () => Promise<unknown>): Promise<Error> {
  try {
    await call();
  } catch (err) {
    return err as Error;
  }
  throw new Error("resolved instead of refusing");
}

describe("ctx.llm.complete", () => {
  const granted = { slug: "intake", functions: { f: { llm: { enabled: true } }, g: {} } };
  const answer = {
    text: '{"ok":true}',
    json: { ok: true },
    model: "claude-sonnet",
    stopReason: "end_turn" as const,
    usage: { inputTokens: 7, outputTokens: 3, cacheReadTokens: 0, cacheWriteTokens: 0 }
  };
  const request = { content: [{ type: "text" as const, text: "hi" }] };

  it("refuses without llm.enabled, with the label an app matches on", async () => {
    const t = createTestContext(granted, { function: "g", llm: () => answer });
    const err = await refusal(() => t.ctx.llm.complete(request));
    expect(err.name).toBe(HOST_ERROR_NAME);
    expect(err.message).toBe(`ctx.llm.complete: ${REFUSALS.llm.refusal}`);
    expect(err.message).toContain("LlmCapabilityMissing");
    expect(t.calls).toMatchObject([{ op: "llm.complete", outcome: "refused" }]);
  });

  it("answers from the option the test supplies and records the call", async () => {
    const seen: unknown[] = [];
    const t = createTestContext(granted, {
      function: "f",
      llm: async (r) => {
        seen.push(r);
        return answer;
      }
    });
    expect(await t.ctx.llm.complete(request)).toEqual(answer);
    expect(seen).toEqual([request]);
    expect(t.callsTo("llm.complete")).toMatchObject([{ args: request, outcome: "ok" }]);
  });

  it("says plainly when the test gave no answer", async () => {
    const t = createTestContext(granted, { function: "f" });
    const err = await refusal(() => t.ctx.llm.complete(request));
    expect(err.message).toContain("no llm answer was given to the testing context");
    expect(err.name).not.toBe(HOST_ERROR_NAME);
  });

  it("refuses the 21st call, as the host does, and answers the first 20", async () => {
    let asked = 0;
    const t = createTestContext(granted, {
      function: "f",
      llm: () => {
        asked += 1;
        return answer;
      }
    });
    for (let i = 0; i < 20; i += 1) await t.ctx.llm.complete(request);
    const err = await refusal(() => t.ctx.llm.complete(request));
    expect(err.name).toBe(HOST_ERROR_NAME);
    expect(err.message).toBe(
      "ctx.llm.complete: LlmCallLimit: this invocation exceeded the 20-call limit of ctx.llm.complete"
    );
    expect(asked).toBe(20);
  });

  describe("document and image blocks", () => {
    const manifest = (storage: Record<string, boolean>) => ({
      slug: "intake",
      functions: { f: { llm: { enabled: true }, storage } }
    });
    const b64 = (bytes: number[]) => Buffer.from(bytes).toString("base64");
    const PDF = Buffer.from("%PDF-1.7 invoice").toString("base64");
    const PNG = b64([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2]);

    // A block names an object by the full key, as `put` returns it.
    const K = (pathname: string) =>
      createTestContext(manifest({ read: true }), { function: "f" }).storageKey(pathname);

    async function ask(content: unknown, storage = { read: true, write: true }) {
      const t = createTestContext(manifest(storage), { function: "f", llm: () => answer });
      if (storage.write) {
        await t.ctx.storage.put("in/a.pdf", PDF, {
          encoding: "base64",
          contentType: "application/pdf"
        });
        await t.ctx.storage.put("in/b.png", PNG, { encoding: "base64", contentType: "image/png" });
        await t.ctx.storage.put("in/c.txt", "plain words", { contentType: "text/plain" });
      }
      return { t, run: () => t.ctx.llm.complete({ content } as never) };
    }

    it("passes a stored PDF and picture with the text, and hands the request on as written", async () => {
      const content = [
        { type: "document", storageKey: K("in/a.pdf"), title: "Invoice" },
        { type: "image", storageKey: K("in/b.png") },
        { type: "text", text: "read" }
      ];
      const { run } = await ask(content);
      expect(await run()).toEqual(answer);
    });

    it("refuses a block without storage.read in ctx.storage.get's words", async () => {
      const { t, run } = await ask([{ type: "document", storageKey: K("in/a.pdf") }], {
        read: false,
        write: false
      });
      const err = await refusal(run);
      expect(err.message).toBe(`ctx.storage: ${REFUSALS.storageRead.refusal}`);
      expect(t.callsTo("llm.complete")).toMatchObject([{ outcome: "refused" }]);
    });

    it("needs no storage.read for text alone", async () => {
      const { run } = await ask([{ type: "text", text: "hi" }], { read: false, write: false });
      expect(await run()).toEqual(answer);
    });

    it.each([
      [
        [{ type: "document", storageKey: K("in/none.pdf") }],
        `LlmBadRequest: no stored object at ${K("in/none.pdf")}`
      ],
      [
        [{ type: "document", storageKey: K("in/b.png") }],
        `\`${K("in/b.png")}\` is a document block, so it must be a PDF`
      ],
      [
        [{ type: "image", storageKey: K("in/a.pdf") }],
        `\`${K("in/a.pdf")}\` is an image block, so it must be a PNG, JPEG, GIF or WebP`
      ],
      [[{ type: "image", storageKey: K("in/c.txt") }], `\`${K("in/c.txt")}\` is an image block`],
      [[{ type: "image" }], "each image block needs a `storageKey`"],
      [[{ type: "document", storageKey: K("in/a.pdf"), title: 5 }], "`title` is a string"],
      [[{ type: "image", storageKey: K("in/b.png"), title: "x" }], "only a document block has one"],
      [[{ type: "audio", storageKey: "x" }], '`type` "text", "document" or "image"'],
      [[], "`content` must be a non-empty array of content blocks"]
    ])("refuses %j as the host does", async (content, said) => {
      const { run } = await ask(content);
      const err = await refusal(run);
      expect(err.name).toBe(HOST_ERROR_NAME);
      expect(err.message).toContain("LlmBadRequest: ");
      expect(err.message).toContain(said);
    });

    it("refuses a short or foreign storageKey in storage's words, under the LlmBadRequest label", async () => {
      const short = await ask([{ type: "document", storageKey: "in/a.pdf" }]);
      const err = await refusal(short.run);
      expect(err.name).toBe(HOST_ERROR_NAME);
      expect(err.message).toBe(
        "ctx.llm.complete: LlmBadRequest: storage access denied: key 'in/a.pdf' is outside this app's storage"
      );
      const foreign = "customer-app-storage/7e57ed00-0000-4000-8000-0000000000ff/in/a.pdf";
      const other = await ask([{ type: "image", storageKey: foreign }]);
      expect((await refusal(other.run)).message).toBe(
        `ctx.llm.complete: LlmBadRequest: storage access denied: key '${foreign}' is outside this app's storage`
      );
    });

    it("refuses more than ten document and image blocks", async () => {
      const block = { type: "image", storageKey: K("in/b.png") };
      const { run } = await ask(Array.from({ length: 11 }, () => block));
      expect((await refusal(run)).message).toContain(
        "11 document and image blocks in one call, past the 10 one call may carry"
      );
      const ten = await ask(Array.from({ length: 10 }, () => block));
      expect(await ten.run()).toEqual(answer);
    });

    it("refuses objects over 32 MiB together, and passes exactly that many", async () => {
      const MiB = 1024 * 1024;
      const two = [
        { type: "document", storageKey: K("in/a.pdf") },
        { type: "image", storageKey: K("in/b.png") }
      ];
      const over = await ask(two);
      over.t.state.storage.get(K("in/a.pdf"))!.size = 16 * MiB;
      over.t.state.storage.get(K("in/b.png"))!.size = 16 * MiB + 1;
      expect((await refusal(over.run)).message).toContain(
        `the stored objects are ${32 * MiB + 1} bytes together, past the ${32 * MiB} one call may carry`
      );
      const exact = await ask(two);
      exact.t.state.storage.get(K("in/a.pdf"))!.size = 16 * MiB;
      exact.t.state.storage.get(K("in/b.png"))!.size = 16 * MiB;
      expect(await exact.run()).toEqual(answer);
    });

    it("names a missing object before it checks the total", async () => {
      const { run } = await ask([
        { type: "document", storageKey: K("in/a.pdf") },
        { type: "document", storageKey: K("in/gone.pdf") }
      ]);
      expect((await refusal(run)).message).toContain(`no stored object at ${K("in/gone.pdf")}`);
    });

    it("counts a key and a title in UTF-8 bytes, as the host does", async () => {
      // 600 characters, 1200 bytes: under 1024 UTF-16 units, over 1024 bytes.
      const wide = "\u00e9".repeat(600);
      const key = await ask([{ type: "document", storageKey: wide }]);
      expect((await refusal(key.run)).message).toContain("up to 1024 bytes");
      const title = await ask([{ type: "document", storageKey: K("in/a.pdf"), title: wide }]);
      expect((await refusal(title.run)).message).toContain("up to 1024 bytes");
      // 400 characters, 800 bytes: fine.
      const ok = await ask([
        { type: "document", storageKey: K("in/a.pdf"), title: "\u00e9".repeat(400) }
      ]);
      expect(await ok.run()).toEqual(answer);
    });
  });
});

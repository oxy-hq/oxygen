// The `content` blocks of `ctx.llm.complete` that name a stored PDF or picture, held
// to what the host holds them to (`host/llm_attachments.rs`): the same refusals in the
// same words, so a test that passes here is not refused there for the block.

import { StorageRuleError, validateKey } from "./storage-keys";
import type { StoredObject } from "./stores";

/** The most `document` and `image` blocks one call may carry (`MAX_ATTACHMENTS`). */
export const MAX_LLM_ATTACHMENTS = 10;
/** The most the objects of one call may be together, in bytes (`MAX_ATTACHMENT_BYTES`). */
export const MAX_LLM_ATTACHMENT_BYTES = 32 * 1024 * 1024;
const MAX_KEY_BYTES = 1024;

/** What the checks need from the testing context. */
export interface LlmBlockHost {
  storage: Map<string, StoredObject>;
  /** Throws the `StorageCapabilityMissing` refusal of `ctx.storage.get` when the function lacks `storage.read`. */
  requireStorageRead(): void;
  /** An `LlmBadRequest` error. */
  bad(why: string): Error;
  /**
   * A refusal of the key itself, as `storage::head` raises it: the storage plane's
   * own words, with no `LlmBadRequest:` label, under the `ctx.llm.complete` surface.
   */
  storageRefusal(message: string): Error;
}

type Reference = { type: "document" | "image"; key: string };

/**
 * The object a block names. The key goes through `validate_in` first, as the host's
 * `storage::head` and `get` do, so a short or foreign key is refused before any lookup.
 */
function lookup(host: LlmBlockHost, key: string): StoredObject {
  let full: string;
  try {
    full = validateKey(key);
  } catch (err) {
    if (err instanceof StorageRuleError) throw host.storageRefusal(err.message);
    throw err;
  }
  const object = host.storage.get(full);
  if (!object) throw host.bad(`no stored object at ${key}`);
  return object;
}

/** The first bytes of a stored object (its body is base64). */
function head(object: StoredObject): Uint8Array {
  const text = object.body.replace(/\s+/g, "").slice(0, 16);
  const padded = text.padEnd(Math.ceil(text.length / 4) * 4, "=");
  try {
    return Uint8Array.from(atob(padded), (c) => c.charCodeAt(0));
  } catch {
    return new Uint8Array();
  }
}

const ascii = (s: string): number[] => Array.from({ length: s.length }, (_, i) => s.charCodeAt(i));

/** A string's length in UTF-8 bytes, as the host counts it (no `TextEncoder`, so no runtime is assumed). */
export function utf8Length(s: string): number {
  let bytes = 0;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c < 0x80) bytes += 1;
    else if (c < 0x800) bytes += 2;
    else if (c >= 0xd800 && c <= 0xdbff && i + 1 < s.length) {
      const next = s.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes += 4;
        i++;
      } else bytes += 3;
    } else bytes += 3;
  }
  return bytes;
}
const startsWith = (bytes: Uint8Array, prefix: number[]): boolean =>
  prefix.every((b, i) => bytes[i] === b);

const isPdf = (bytes: Uint8Array): boolean => startsWith(bytes, ascii("%PDF-"));

function isImage(bytes: Uint8Array): boolean {
  const signatures = [
    [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a],
    [0xff, 0xd8, 0xff],
    ascii("GIF87a"),
    ascii("GIF89a")
  ];
  const webp = startsWith(bytes, ascii("RIFF")) && startsWith(bytes.slice(8), ascii("WEBP"));
  return webp || signatures.some((s) => startsWith(bytes, s));
}

function textBlock(host: LlmBlockHost, block: Record<string, unknown>): void {
  if (typeof block.text !== "string") throw host.bad("each text block needs a string `text`");
}

function attachmentBlock(
  host: LlmBlockHost,
  block: Record<string, unknown>,
  type: "document" | "image"
): Reference {
  const { storageKey: key, title } = block;
  if (typeof key !== "string" || key === "" || utf8Length(key) > MAX_KEY_BYTES) {
    throw host.bad(
      `each ${type} block needs a \`storageKey\`: a key in this app's storage, up to ${MAX_KEY_BYTES} bytes`
    );
  }
  const titleOk =
    title === undefined ||
    title === null ||
    (typeof title === "string" && utf8Length(title) <= MAX_KEY_BYTES && type === "document");
  if (!titleOk) {
    throw host.bad("`title` is a string of up to 1024 bytes, and only a document block has one");
  }
  return { type, key };
}

/** The references among `content`'s blocks, after each block is checked. */
function referencesOf(host: LlmBlockHost, content: unknown): Reference[] {
  if (!Array.isArray(content) || content.length === 0) {
    throw host.bad("`content` must be a non-empty array of content blocks");
  }
  const refs: Reference[] = [];
  for (const block of content) {
    if (typeof block !== "object" || block === null || Array.isArray(block)) {
      throw host.bad("each `content` block must be an object");
    }
    const b = block as Record<string, unknown>;
    if (b.type === "text") textBlock(host, b);
    else if (b.type === "document" || b.type === "image")
      refs.push(attachmentBlock(host, b, b.type));
    else throw host.bad('each `content` block must have `type` "text", "document" or "image"');
  }
  return refs;
}

/** Sizes are asked first, so a missing object and an oversized total are refused before any is read. */
function checkTotal(host: LlmBlockHost, refs: Reference[]): void {
  let total = 0;
  for (const { key } of refs) {
    total += lookup(host, key).size;
  }
  if (total > MAX_LLM_ATTACHMENT_BYTES) {
    throw host.bad(
      `the stored objects are ${total} bytes together, past the ${MAX_LLM_ATTACHMENT_BYTES} one call may carry`
    );
  }
}

function readOne(host: LlmBlockHost, { type, key }: Reference): void {
  const bytes = head(lookup(host, key));
  if (type === "document" && !isPdf(bytes)) {
    throw host.bad(
      `\`${key}\` is a document block, so it must be a PDF, and the stored bytes do not start with \`%PDF-\``
    );
  }
  if (type === "image" && !isImage(bytes)) {
    throw host.bad(
      `\`${key}\` is an image block, so it must be a PNG, JPEG, GIF or WebP picture, and the stored bytes are none of them`
    );
  }
}

/** Throws what the host throws for the blocks of `content`; returns when it would read them. */
export function checkLlmBlocks(host: LlmBlockHost, content: unknown): void {
  const refs = referencesOf(host, content);
  if (refs.length > MAX_LLM_ATTACHMENTS) {
    throw host.bad(
      `${refs.length} document and image blocks in one call, past the ${MAX_LLM_ATTACHMENTS} one call may carry`
    );
  }
  if (refs.length === 0) return;
  host.requireStorageRead();
  checkTotal(host, refs);
  for (const ref of refs) readOne(host, ref);
}

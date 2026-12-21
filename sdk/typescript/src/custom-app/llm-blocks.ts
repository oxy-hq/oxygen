// The blocks of a `ctx.llm.complete` request's `content` (re-exported by `function-context.ts`).

/** One block of text in a {@link LlmCompleteRequest}. */
export interface LlmTextBlock {
  type: "text";
  text: string;
}

/**
 * A stored PDF, read by the host from this app's storage silo: the bytes never enter the
 * function. Needs the function's `storage.read` capability as well as `llm`. The host decides
 * it is a PDF from its first bytes (`%PDF-`), not from this block or the stored content type.
 * Sent to the model before the text, in the order given. One call may carry at most 10
 * document and image blocks, and their stored objects may total at most 32 MiB.
 */
export interface LlmDocumentBlock {
  type: "document";
  /** A key in this app's storage silo. PDF only. */
  storageKey: string;
  /** A name the model is told the document has. */
  title?: string;
}

/** A stored picture, read by the host like {@link LlmDocumentBlock}, with the same bounds. */
export interface LlmImageBlock {
  type: "image";
  /** A key in this app's storage silo. PNG, JPEG, GIF or WebP. */
  storageKey: string;
}

/** One block of `content`: text, or a stored PDF or picture. */
export type LlmContentBlock = LlmTextBlock | LlmDocumentBlock | LlmImageBlock;

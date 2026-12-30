/**
 * The files of an app. A page puts one straight into the platform's store, at
 * an address that a function of the app gave it, and reads it at another.
 *
 * The SDK's test context, which stands in for the platform, makes such
 * addresses up. In what a function answers they become addresses of the server
 * that the page came from, and that server keeps the files.
 */

import type { IncomingMessage, ServerResponse } from "node:http";
import type { StoredObject } from "@oxy-hq/sdk/testing";

/** Each by its key. */
export type Files = Map<string, StoredObject>;

const MADE_UP = "https://storage.example.test/";
const HERE = "/files-of-the-app/";
const NO_FILE = { contentType: "text/plain", body: "" };

/** Whether `address` is that of a file of the app. */
export const isStored = (address: string): boolean => new URL(address).pathname.startsWith(HERE);

/** What a function answers, with the addresses of its files on the server at `origin`. */
export const withFilesAt = (origin: string, text: string): string =>
  text.replaceAll(MADE_UP, origin + HERE);

export async function bytesOf(request: IncomingMessage): Promise<Buffer> {
  const chunks: Buffer[] = [];
  for await (const chunk of request) chunks.push(chunk as Buffer);
  return Buffer.concat(chunks);
}

/** Takes in or hands out the file that `path` names; `false` when it names none. */
export async function sendStored(
  request: IncomingMessage,
  response: ServerResponse,
  path: string,
  files: Files
): Promise<boolean> {
  const [way, ...rest] = path.startsWith(HERE) ? path.slice(HERE.length).split("/") : [];
  const key = rest.join("/");
  if (way === "put" && request.method === "PUT") {
    const bytes = await bytesOf(request);
    const contentType = request.headers["content-type"] ?? null;
    const lastModified = new Date().toISOString();
    const body = bytes.toString("base64");
    files.set(key, { key, body, contentType, size: bytes.length, lastModified });
    response.end();
    return true;
  }
  if (way !== "get") return false;
  // A made-up row may name a file that nobody has added.
  const { contentType, body } = files.get(key) ?? NO_FILE;
  response.writeHead(body ? 200 : 404, {
    "content-type": contentType ?? "application/octet-stream"
  });
  response.end(body ? Buffer.from(body, "base64") : "There is no such file: the row is made up.");
  return true;
}

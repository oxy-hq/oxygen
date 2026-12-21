// The test context's `ctx.storage`, out of `context.ts`: gated as the host gates it,
// holding objects in a Map keyed by the FULL silo key, and applying the host's key
// rules (`storage-keys.ts`) to every op, so a test catches code that assumes a key
// equals the pathname it asked for.

import type { OxyFunctionContext } from "../custom-app/function-context";
import type { HostOpImpl } from "./context";
import { type HostOp, SURFACES } from "./host-contract";
import { hostError } from "./host-error";
import {
  listLimit,
  listPrefix,
  MAX_LIST_LIMIT,
  normalizeKey,
  StorageRuleError,
  validateKey
} from "./storage-keys";
import type { StoredObject } from "./stores";

/** What the fake reads from the test context it is built in. */
export interface StorageDeps {
  /** `state.storage`: every object, by full key. */
  objects: Map<string, StoredObject>;
  op: (name: HostOp, args: Record<string, unknown>, impl: HostOpImpl) => Promise<unknown>;
  /** Throws the capability refusal of the named op. */
  requireStorage(opName: string): void;
  /** The context's base64 helpers (they hold Node's facilities, which `t.run` removes). */
  codec: {
    byteLength(base64: string): number;
    fromText(text: string): string;
    toText(base64: string): string;
  };
}

const metadata = (o: StoredObject) => ({
  key: o.key,
  size: o.size,
  contentType: o.contentType,
  lastModified: o.lastModified
});

/** `getUploadUrl`'s destination: `pathname`, else `filename` under `uploads/`. */
function uploadPathname(a: Record<string, unknown>): string {
  if (typeof a.pathname === "string") return a.pathname;
  if (typeof a.filename === "string") return `uploads/${a.filename}`;
  // The host's own message already names the op; the isolate then adds the surface.
  throw hostError(SURFACES.storage, "ctx.storage.getUploadUrl: `pathname` is required");
}

/** `delete`'s keys, validated: at most 1000, each inside the silo, or none is removed. */
function keysToDelete(a: Record<string, unknown>): string[] {
  const keys = Array.isArray(a.keys) ? (a.keys as string[]) : [String(a.key)];
  if (keys.length > MAX_LIST_LIMIT) {
    throw new StorageRuleError("invalid", `delete accepts at most ${MAX_LIST_LIMIT} keys per call`);
  }
  return keys.map(validateKey);
}

/** `ctx.storage` as `__buildCtx` binds it. */
export function fakeStorage(deps: StorageDeps): OxyFunctionContext["storage"] {
  const { objects, codec } = deps;
  const now = () => new Date().toISOString();
  const store = (key: string, body: string, contentType: string | null): StoredObject => {
    const object = { key, body, contentType, size: codec.byteLength(body), lastModified: now() };
    objects.set(key, object);
    return object;
  };
  const written = (key: string, stored: StoredObject) => ({
    key,
    size: stored.size,
    contentType: stored.contentType ?? "application/octet-stream"
  });
  // A key rule's refusal, thrown as the host's: `ctx.storage: <StorageError>`.
  const storageOp = (name: string, args: Record<string, unknown>, impl: HostOpImpl) =>
    deps.op(`storage.${name}` as HostOp, args, (a) => {
      deps.requireStorage(name);
      try {
        return impl(a);
      } catch (err) {
        throw err instanceof StorageRuleError ? hostError(SURFACES.storage, err.message) : err;
      }
    });
  return {
    getUploadUrl: (opts) =>
      storageOp("getUploadUrl", { ...opts }, (a) => {
        const key = normalizeKey(uploadPathname(a), true);
        return { url: `https://storage.example.test/put/${key}`, key, expiresAt: now() };
      }) as ReturnType<OxyFunctionContext["storage"]["getUploadUrl"]>,
    getDownloadUrl: (key, opts) =>
      storageOp("getDownloadUrl", { key: String(key), ...opts }, (a) => ({
        url: `https://storage.example.test/get/${validateKey(String(a.key))}`,
        expiresAt: now()
      })) as ReturnType<OxyFunctionContext["storage"]["getDownloadUrl"]>,
    put: (pathname, body, opts) =>
      storageOp("put", { pathname: String(pathname), body: String(body), ...opts }, (a) => {
        const key = normalizeKey(String(a.pathname), Boolean(a.addRandomSuffix));
        if (objects.has(key) && !a.allowOverwrite) {
          throw new StorageRuleError(
            "conflict",
            `'${key}' already exists; pass allowOverwrite to replace it or addRandomSuffix to store alongside it`
          );
        }
        const base64 = a.encoding === "base64" ? String(a.body) : codec.fromText(String(a.body));
        return written(key, store(key, base64, (a.contentType as string | undefined) ?? null));
      }) as ReturnType<OxyFunctionContext["storage"]["put"]>,
    get: (key, opts) =>
      storageOp("get", { key: String(key), ...opts }, (a) => {
        const object = objects.get(validateKey(String(a.key)));
        if (!object) return null;
        const base64 = a.encoding === "base64";
        return {
          body: base64 ? object.body : codec.toText(object.body),
          contentType: object.contentType,
          size: object.size,
          encoding: base64 ? "base64" : "utf8"
        };
      }) as ReturnType<OxyFunctionContext["storage"]["get"]>,
    head: (key) =>
      storageOp("head", { key: String(key) }, (a) => {
        const object = objects.get(validateKey(String(a.key)));
        return object ? metadata(object) : null;
      }) as ReturnType<OxyFunctionContext["storage"]["head"]>,
    list: (opts) =>
      storageOp("list", { ...opts }, (a) => {
        const prefix = listPrefix(typeof a.prefix === "string" ? a.prefix : undefined);
        const limit = listLimit(a.limit);
        const offset = a.cursor ? Number(a.cursor) : 0;
        const keys = [...objects.keys()].filter((k) => k.startsWith(prefix)).sort();
        const page = keys
          .slice(offset, offset + limit)
          .map((k) => metadata(objects.get(k) as StoredObject));
        const hasMore = offset + limit < keys.length;
        return { objects: page, cursor: hasMore ? String(offset + limit) : null, hasMore };
      }) as ReturnType<OxyFunctionContext["storage"]["list"]>,
    delete: (keyOrKeys) =>
      storageOp(
        "delete",
        Array.isArray(keyOrKeys) ? { keys: keyOrKeys.map(String) } : { key: String(keyOrKeys) },
        (a) => {
          const keys = keysToDelete(a);
          for (const k of keys) objects.delete(k);
          return { deleted: keys.length };
        }
      ) as ReturnType<OxyFunctionContext["storage"]["delete"]>,
    copy: (fromKey, toPathname, opts) =>
      storageOp(
        "copy",
        { fromKey: String(fromKey), toPathname: String(toPathname), ...opts },
        (a) => {
          // The host's order: the source key, the destination, then the objects
          // themselves (an existing destination before a missing source).
          const from = validateKey(String(a.fromKey));
          const key = normalizeKey(String(a.toPathname), false);
          if (from === key) {
            throw new StorageRuleError("invalid", "copy source and destination are the same key");
          }
          if (objects.has(key) && !a.allowOverwrite) {
            throw new StorageRuleError(
              "conflict",
              `'${key}' already exists; pass allowOverwrite to replace it`
            );
          }
          const source = objects.get(from);
          if (!source) {
            throw new StorageRuleError("notFound", `copy source '${from}' does not exist`);
          }
          return written(key, store(key, source.body, source.contentType));
        }
      ) as ReturnType<OxyFunctionContext["storage"]["copy"]>
  };
}

// The storage fake's KEYS, as the host gives them. A function that asks for
// `reports/a.txt` gets `customer-app-storage/<app id>/reports/a.txt` back, the
// read ops accept only that full key, and `list` returns it. An app that
// assumed a key equals the pathname it asked for passed its tests against the
// old fake and failed on the host; these tests hold the fake to the host's
// rules (`normalize_in` and `validate_in`, named in `storage-keys.ts`).

import { describe, expect, it } from "vitest";
import { createTestContext } from "./context";
import { HOST_ERROR_NAME } from "./host-error";

const APP_ID = "7e57ed00-0000-4000-8000-000000000001";
const SILO = `customer-app-storage/${APP_ID}/`;
const OTHER_SILO = "customer-app-storage/7e57ed00-0000-4000-8000-0000000000ff/";

const manifest = {
  schemaVersion: 2,
  slug: "storage-keys",
  functions: { f: { storage: { read: true, write: true } } }
};

const fresh = () => createTestContext(manifest, { function: "f" });

async function refusal(call: () => Promise<unknown>): Promise<Error> {
  try {
    await call();
  } catch (err) {
    return err as Error;
  }
  throw new Error("resolved instead of refusing");
}

const denied = (key: string) =>
  `ctx.storage: storage access denied: key '${key}' is outside this app's storage`;

describe("storage keys: what put and getUploadUrl return", () => {
  it("put returns the full silo key, the one t.storageKey names", async () => {
    const t = fresh();
    const { key } = await t.ctx.storage.put("reports/a.txt", "x");
    expect(key).toBe(`${SILO}reports/a.txt`);
    expect(key).toBe(t.storageKey("reports/a.txt"));
    expect([...t.state.storage.keys()]).toEqual([key]);
  });

  it("put with addRandomSuffix puts 8 hex characters before the extension", async () => {
    const t = fresh();
    const { key } = await t.ctx.storage.put("reports/a.txt", "x", { addRandomSuffix: true });
    expect(key.startsWith(SILO)).toBe(true);
    expect(key).toMatch(/reports\/a-[0-9a-f]{8}\.txt$/);
  });

  it("put gives an extensionless name its suffix at the end", async () => {
    const t = fresh();
    const { key } = await t.ctx.storage.put("notes/readme", "x", { addRandomSuffix: true });
    expect(key).toMatch(/notes\/readme-[0-9a-f]{8}$/);
  });

  it("getUploadUrl returns a full key with the suffix before the extension", async () => {
    const t = fresh();
    const out = await t.ctx.storage.getUploadUrl({
      pathname: "invoices/x.csv",
      contentType: "text/csv",
      contentLength: 10
    });
    expect(out.key).toMatch(new RegExp(`^${SILO}invoices/x-[0-9a-f]{8}\\.csv$`));
    expect(out.key.startsWith("invoices/")).toBe(false);
  });

  it("getUploadUrl with only a filename lands under uploads/", async () => {
    const t = fresh();
    const out = await t.ctx.storage.getUploadUrl({
      filename: "x.csv",
      contentType: "text/csv",
      contentLength: 10
    });
    expect(out.key).toMatch(new RegExp(`^${SILO}uploads/x-[0-9a-f]{8}\\.csv$`));
  });

  it("getUploadUrl with neither a pathname nor a filename is refused, in the host's words", async () => {
    const t = fresh();
    const err = await refusal(() =>
      t.ctx.storage.getUploadUrl({ contentType: "text/csv", contentLength: 10 } as never)
    );
    expect(err.name).toBe(HOST_ERROR_NAME);
    expect(err.message).toBe("ctx.storage: ctx.storage.getUploadUrl: `pathname` is required");
  });

  it("the key getUploadUrl returns works with head, get and delete once stored", async () => {
    const t = fresh();
    const { key } = await t.ctx.storage.getUploadUrl({
      pathname: "invoices/x.csv",
      contentType: "text/csv",
      contentLength: 3
    });
    t.state.storage.set(key, {
      key,
      body: "YWJj",
      contentType: "text/csv",
      size: 3,
      lastModified: "2026-01-01T00:00:00.000Z"
    });
    expect(await t.ctx.storage.head(key)).toMatchObject({ key, size: 3 });
    expect(await t.ctx.storage.get(key)).toMatchObject({ body: "abc" });
    expect(await t.ctx.storage.delete(key)).toEqual({ deleted: 1 });
    expect(await t.ctx.storage.head(key)).toBeNull();
  });

  it("put accepts a full key as its pathname and returns that same key", async () => {
    const t = fresh();
    const first = await t.ctx.storage.put("reports/a.txt", "x");
    const second = await t.ctx.storage.put(first.key, "y", { allowOverwrite: true });
    expect(second.key).toBe(first.key);
    expect(t.state.storage.size).toBe(1);
  });
});

describe("storage: an object round trip", () => {
  it("round-trips an object and pages a list with an offset cursor", async () => {
    const t = fresh();
    const { key } = await t.ctx.storage.put("canary/a.txt", "hello");
    expect(key).toBe(t.storageKey("canary/a.txt"));
    const binary = await t.ctx.storage.put("canary/b.bin", "AQID", {
      encoding: "base64",
      contentType: "application/octet-stream"
    });
    expect(await t.ctx.storage.get(key)).toMatchObject({ body: "hello", encoding: "utf8" });
    expect((await t.ctx.storage.get(binary.key, { encoding: "base64" }))?.body).toBe("AQID");
    expect(await t.ctx.storage.head(t.storageKey("missing"))).toBeNull();
    const page = await t.ctx.storage.list({ prefix: "canary/", limit: 1 });
    expect(page).toMatchObject({ objects: [{ key }], hasMore: true });
    const next = await t.ctx.storage.list({
      prefix: "canary/",
      limit: 1,
      cursor: page.cursor ?? undefined
    });
    expect(next).toMatchObject({
      objects: [{ key: binary.key }],
      hasMore: false,
      cursor: null
    });
    expect(await t.ctx.storage.delete([key, binary.key])).toEqual({ deleted: 2 });
    expect(t.state.storage.size).toBe(0);
  });
});

describe("storage keys: sanitizing, as the host does", () => {
  it("replaces every character outside [A-Za-z0-9._-] with an underscore", async () => {
    const t = fresh();
    const { key } = await t.ctx.storage.put("my reports/q1 (final).pdf", "x");
    expect(key).toBe(`${SILO}my_reports/q1__final_.pdf`);
  });

  it("replaces each code point, not each UTF-16 unit", async () => {
    const t = fresh();
    expect(t.storageKey("a\u{1F600}b.txt")).toBe(`${SILO}a_b.txt`);
  });

  it("never leaves the silo: a .. segment loses its dots and is dropped", async () => {
    const t = fresh();
    const { key } = await t.ctx.storage.put("../../etc/passwd", "x");
    expect(key).toBe(`${SILO}etc/passwd`);
  });

  it("drops empty and . segments, strips leading dots, cuts a segment to 120", async () => {
    const t = fresh();
    expect(t.storageKey("/a//./.hidden/b")).toBe(`${SILO}a/hidden/b`);
    expect(t.storageKey("x".repeat(200))).toBe(`${SILO}${"x".repeat(120)}`);
  });

  it("refuses an empty pathname and one with no usable segment, in the host's words", async () => {
    const t = fresh();
    expect((await refusal(() => t.ctx.storage.put("  ", "x"))).message).toBe(
      "ctx.storage: invalid storage request: pathname must not be empty"
    );
    expect((await refusal(() => t.ctx.storage.put("../..", "x"))).message).toBe(
      "ctx.storage: invalid storage request: pathname '../..' has no usable segments"
    );
    expect((await refusal(() => t.ctx.storage.put(SILO, "x"))).message).toBe(
      "ctx.storage: invalid storage request: pathname must not be empty"
    );
  });

  it("any pathname either refuses or yields a key inside the silo that head accepts", async () => {
    // A hand-rolled generator (fast-check is not a dependency of the SDK): a
    // fixed seed, so a failure is the same failure on every run.
    let seed = 0x2f6e2b1;
    const next = (n: number) => {
      seed = (Math.imul(seed, 1103515245) + 12345) & 0x7fffffff;
      return seed % n;
    };
    const alphabet = [
      "a",
      "Z",
      "0",
      ".",
      "..",
      "/",
      "//",
      " ",
      "-",
      "_",
      "\u00e9",
      "\u{1F600}",
      "%",
      "\\",
      "\t"
    ];
    const t = fresh();
    for (let i = 0; i < 300; i++) {
      const pathname = Array.from({ length: next(10) }, () => alphabet[next(alphabet.length)]).join(
        ""
      );
      let key: string;
      try {
        key = (await t.ctx.storage.put(pathname, "x", { allowOverwrite: true })).key;
      } catch (err) {
        expect((err as Error).message).toMatch(
          /^ctx\.storage: invalid storage request: pathname (must not be empty|'.*' has no usable segments)$/s
        );
        continue;
      }
      expect(key.startsWith(SILO)).toBe(true);
      const relative = key.slice(SILO.length);
      expect(relative).not.toBe("");
      for (const segment of relative.split("/")) {
        expect(segment).not.toBe("");
        expect(segment).not.toBe(".");
        expect(segment).not.toBe("..");
      }
      expect(await t.ctx.storage.head(key)).toMatchObject({ key });
    }
  });
});

describe("storage keys: the read ops want the full key", () => {
  const shortKey = "reports/a.txt";
  const readers: Array<[string, (t: ReturnType<typeof fresh>, key: string) => Promise<unknown>]> = [
    ["get", (t, key) => t.ctx.storage.get(key)],
    ["head", (t, key) => t.ctx.storage.head(key)],
    ["getDownloadUrl", (t, key) => t.ctx.storage.getDownloadUrl(key)],
    ["delete", (t, key) => t.ctx.storage.delete(key)],
    ["copy (as the source)", (t, key) => t.ctx.storage.copy(key, "elsewhere/b.txt")]
  ];

  it.each(readers)("%s refuses a short key", async (_name, call) => {
    const t = fresh();
    await t.ctx.storage.put(shortKey, "x");
    const err = await refusal(() => call(t, shortKey));
    expect(err.name).toBe(HOST_ERROR_NAME);
    expect(err.message).toBe(denied(shortKey));
  });

  it.each(readers)("%s refuses a key of another app's silo", async (_name, call) => {
    const t = fresh();
    const other = `${OTHER_SILO}a.txt`;
    expect((await refusal(() => call(t, other))).message).toBe(denied(other));
  });

  it("refuses a full key with a .. segment as a traversal", async () => {
    const t = fresh();
    const key = `${SILO}a/../../b.txt`;
    expect((await refusal(() => t.ctx.storage.get(key))).message).toBe(
      `ctx.storage: storage access denied: key '${key}' contains a path traversal`
    );
    const dot = `${SILO}a/./b.txt`;
    expect((await refusal(() => t.ctx.storage.head(dot))).message).toBe(
      `ctx.storage: storage access denied: key '${dot}' contains a path traversal`
    );
  });

  it("refuses the bare silo as a key, and trims a leading slash", async () => {
    const t = fresh();
    expect((await refusal(() => t.ctx.storage.get(SILO))).message).toBe(
      "ctx.storage: invalid storage request: key must name an object"
    );
    const { key } = await t.ctx.storage.put("a.txt", "x");
    expect(await t.ctx.storage.head(`/${key}`)).toMatchObject({ key });
  });

  it("get and head answer null for a valid key that is absent; getDownloadUrl does not look", async () => {
    const t = fresh();
    const absent = t.storageKey("nope.txt");
    expect(await t.ctx.storage.get(absent)).toBeNull();
    expect(await t.ctx.storage.head(absent)).toBeNull();
    expect((await t.ctx.storage.getDownloadUrl(absent)).url).toContain(absent);
  });

  it("delete counts the keys it accepted, and refuses more than 1000", async () => {
    const t = fresh();
    expect(await t.ctx.storage.delete([t.storageKey("a"), t.storageKey("b")])).toEqual({
      deleted: 2
    });
    const many = Array.from({ length: 1001 }, (_, i) => t.storageKey(`k${i}`));
    expect((await refusal(() => t.ctx.storage.delete(many))).message).toBe(
      "ctx.storage: invalid storage request: delete accepts at most 1000 keys per call"
    );
  });

  it("delete validates every key before it removes any", async () => {
    const t = fresh();
    const { key } = await t.ctx.storage.put("a.txt", "x");
    await refusal(() => t.ctx.storage.delete([key, "short"]));
    expect(t.state.storage.has(key)).toBe(true);
  });
});

describe("storage keys: list", () => {
  it("returns full keys", async () => {
    const t = fresh();
    await t.ctx.storage.put("canary/a.txt", "x");
    const page = await t.ctx.storage.list();
    expect(page.objects.map((o) => o.key)).toEqual([`${SILO}canary/a.txt`]);
  });

  it("a short prefix and the same prefix as a full key give the same page", async () => {
    const t = fresh();
    await t.ctx.storage.put("canary/a.txt", "x");
    await t.ctx.storage.put("canary/b.txt", "x");
    await t.ctx.storage.put("other/c.txt", "x");
    const short = await t.ctx.storage.list({ prefix: "canary/" });
    const full = await t.ctx.storage.list({ prefix: `${SILO}canary/` });
    const slash = await t.ctx.storage.list({ prefix: "/canary/" });
    expect(short.objects.map((o) => o.key)).toEqual([`${SILO}canary/a.txt`, `${SILO}canary/b.txt`]);
    expect(full).toEqual(short);
    expect(slash).toEqual(short);
  });

  it("refuses a prefix with a .. segment", async () => {
    const t = fresh();
    expect((await refusal(() => t.ctx.storage.list({ prefix: "a/../b" }))).message).toBe(
      "ctx.storage: storage access denied: list prefix 'a/../b' contains a path traversal"
    );
  });

  it("a blank prefix lists the whole silo, not another app's", async () => {
    const t = fresh();
    t.state.storage.set(`${OTHER_SILO}z.txt`, {
      key: `${OTHER_SILO}z.txt`,
      body: "",
      contentType: null,
      size: 0,
      lastModified: "2026-01-01T00:00:00.000Z"
    });
    await t.ctx.storage.put("a.txt", "x");
    const page = await t.ctx.storage.list({ prefix: "  " });
    expect(page.objects.map((o) => o.key)).toEqual([`${SILO}a.txt`]);
  });

  it("pages 100 by default, with hasMore and a cursor, and clamps limit to 1000", async () => {
    const t = fresh();
    for (let i = 0; i < 1101; i++) {
      const key = t.storageKey(`n/${String(i).padStart(4, "0")}`);
      t.state.storage.set(key, {
        key,
        body: "",
        contentType: null,
        size: 0,
        lastModified: "2026-01-01T00:00:00.000Z"
      });
    }
    const first = await t.ctx.storage.list({ prefix: "n/" });
    expect(first.objects).toHaveLength(100);
    expect(first.hasMore).toBe(true);
    const next = await t.ctx.storage.list({ prefix: "n/", cursor: first.cursor ?? undefined });
    expect(next.objects[0]?.key).toBe(t.storageKey("n/0100"));
    expect((await t.ctx.storage.list({ prefix: "n/", limit: 5000 })).objects).toHaveLength(1000);
    expect((await t.ctx.storage.list({ prefix: "n/", limit: 0 })).objects).toHaveLength(1);
  });

  it("exactly 100 objects is one page with no more", async () => {
    const t = fresh();
    for (let i = 0; i < 100; i++) await t.ctx.storage.put(`p/${i}`, "x");
    const page = await t.ctx.storage.list({ prefix: "p/" });
    expect(page).toMatchObject({ hasMore: false, cursor: null });
    expect(page.objects).toHaveLength(100);
  });
});

describe("storage keys: conflicts and copy", () => {
  it("put onto an existing key without allowOverwrite gives the host's message", async () => {
    const t = fresh();
    const { key } = await t.ctx.storage.put("a.txt", "x");
    expect((await refusal(() => t.ctx.storage.put("a.txt", "y"))).message).toBe(
      `ctx.storage: storage conflict: '${key}' already exists; pass allowOverwrite to replace it or addRandomSuffix to store alongside it`
    );
    expect(await t.ctx.storage.put("a.txt", "y", { addRandomSuffix: true })).toMatchObject({
      size: 1
    });
  });

  it("copy returns the full destination key", async () => {
    const t = fresh();
    const { key } = await t.ctx.storage.put("a.txt", "hello");
    const copied = await t.ctx.storage.copy(key, "b/c d.txt");
    expect(copied.key).toBe(`${SILO}b/c_d.txt`);
    expect(await t.ctx.storage.get(copied.key)).toMatchObject({ body: "hello" });
  });

  it("copy refuses the same key, an existing destination and a missing source", async () => {
    const t = fresh();
    const { key } = await t.ctx.storage.put("a.txt", "x");
    const { key: other } = await t.ctx.storage.put("b.txt", "y");
    expect((await refusal(() => t.ctx.storage.copy(key, "a.txt"))).message).toBe(
      "ctx.storage: invalid storage request: copy source and destination are the same key"
    );
    expect((await refusal(() => t.ctx.storage.copy(key, "b.txt"))).message).toBe(
      `ctx.storage: storage conflict: '${other}' already exists; pass allowOverwrite to replace it`
    );
    const missing = t.storageKey("ghost.txt");
    expect((await refusal(() => t.ctx.storage.copy(missing, "c.txt"))).message).toBe(
      `ctx.storage: storage object not found: copy source '${missing}' does not exist`
    );
    expect((await t.ctx.storage.copy(key, "b.txt", { allowOverwrite: true })).key).toBe(other);
  });

  it("still runs the capability gate first", async () => {
    const t = createTestContext(
      { slug: "s", functions: { f: { storage: { read: true } } } },
      { function: "f" }
    );
    expect((await refusal(() => t.ctx.storage.put("short", "x"))).message).toMatch(
      /^ctx\.storage: /
    );
    expect((await refusal(() => t.ctx.storage.put("short", "x"))).message).not.toContain(
      "invalid storage request"
    );
  });
});

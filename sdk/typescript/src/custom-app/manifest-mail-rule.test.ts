import { describe, expect, it } from "vitest";
import { validateOxyAppManifest } from "./manifest-validate";

const messages = (functions: Record<string, unknown>): string[] =>
  validateOxyAppManifest({ schemaVersion: 2, slug: "x", functions })
    .filter((i) => i.level === "error")
    .map((i) => i.message);
const issues = (functions: Record<string, unknown>) =>
  validateOxyAppManifest({ schemaVersion: 2, slug: "x", functions }).filter(
    (i) => i.level === "error"
  );

const receive = (mail: unknown, extra: Record<string, unknown> = {}) => ({
  receive: { mail, storage: { read: true }, ...extra }
});

describe("`mail` on a function", () => {
  it("is a surface: no route default, no unknown-key warning", () => {
    const all = validateOxyAppManifest({
      schemaVersion: 2,
      slug: "x",
      functions: receive({})
    });
    expect(all).toEqual([]);
  });

  it("accepts mail with allowFrom: exact addresses and *@domain", () => {
    expect(
      messages(receive({ allowFrom: ["*@costco.com", "ap@vendor.example", "A@B.IO"] }))
    ).toEqual([]);
    expect(messages(receive({ allowFrom: [] }))).toEqual([]);
    expect(
      messages(receive({ allowFrom: Array.from({ length: 50 }, (_, i) => `u${i}@a.io`) }))
    ).toEqual([]);
  });

  it("refuses more than 50 allowFrom entries", () => {
    const list = Array.from({ length: 51 }, (_, i) => `u${i}@a.io`);
    expect(messages(receive({ allowFrom: list }))).toEqual([
      `functions.receive.mail.allowFrom has 51 entries; the most is 50. List at most 50 senders, each an address (ap@vendor.example) or a whole domain (*@vendor.example).`
    ]);
  });

  it("refuses an entry that is neither an address nor *@domain", () => {
    for (const bad of [
      "costco.com",
      "*costco.com",
      "*@",
      "@costco.com",
      "a@b@c.com",
      "x*@a.io",
      "a b@c.io",
      "*@*.io",
      "a@localhost",
      "a@b..io",
      "a@.b.io",
      "a@b.io.",
      ""
    ]) {
      const found = messages(receive({ allowFrom: ["ok@a.io", bad] }));
      expect(found, JSON.stringify(bad)).toEqual([
        `functions.receive.mail.allowFrom entry ${JSON.stringify(bad)} is neither an address nor *@domain. List at most 50 senders, each an address (ap@vendor.example) or a whole domain (*@vendor.example).`
      ]);
    }
  });

  it("refuses a mail block that is not an object, and a non-array allowFrom", () => {
    expect(messages(receive("yes")).length).toBeGreaterThan(0);
    expect(messages(receive({ allowFrom: "*@a.io" })).length).toBeGreaterThan(0);
  });

  it("refuses mail beside readOnly", () => {
    expect(messages(receive({}, { readOnly: true }))[0]).toContain("readOnly: true and mail.");
  });

  it("refuses mail beside access", () => {
    expect(messages(receive({}, { access: "admin" }))).toEqual([
      'Function "receive" declares access and mail. A message is sent by someone outside the app, not a person the app resolved a role for, so an access gate would apply to no one. Delete functions.receive.access, or move the mail handler to its own function: the sender policy (org members and allowFrom) is its gate.'
    ]);
  });

  it("allows only one function to declare mail", () => {
    const found = issues({ one: { mail: {}, storage: { read: true } }, two: receive({}).receive });
    expect(found.map((i) => [i.path, i.message])).toEqual([
      [
        "functions.two.mail",
        'Functions "one" and "two" both declare mail. An app\'s address reaches one function. Keep mail on one of them and have it hand the message on, or delete functions.two.mail.'
      ]
    ]);
  });

  it("requires storage.read, since mail is handed over as storage keys", () => {
    const expected = [
      'Function "receive" declares mail without storage.read. A message reaches the function as storage keys (its body and attachments), which it reads with ctx.storage. Add "storage": { "read": true } to functions.receive.'
    ];
    expect(messages({ receive: { mail: {} } })).toEqual(expected);
    expect(messages({ receive: { mail: {}, storage: { write: true } } })).toEqual(expected);
    expect(messages({ receive: { mail: {}, storage: { read: false } } })).toEqual(expected);
  });

  it("an app with no mail function is unchanged", () => {
    expect(messages({ a: { route: true }, b: { schedule: "* * * * *" } })).toEqual([]);
  });
});

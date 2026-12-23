import { describe, expect, it } from "vitest";
import { buildTestMessage, type TestMessage } from "./testMessage";

const base: TestMessage = {
  from: "ap@vendor.test",
  to: "app@mail.test",
  subject: "Invoice 42",
  text: "Hello",
  id: "0-1",
  date: new Date("2026-12-23T10:00:00Z")
};

/** Header lines (unfolded) and the body, split where the first empty line is. */
const split = (raw: string) => {
  const at = raw.indexOf("\r\n\r\n");
  return {
    headers: raw.slice(0, at).replace(/\r\n /g, " ").split("\r\n"),
    body: raw.slice(at + 4)
  };
};
const names = (raw: string) => split(raw).headers.map((line) => line.split(":")[0]);
const header = (raw: string, name: string) =>
  split(raw)
    .headers.find((line) => line.startsWith(`${name}: `))
    ?.slice(name.length + 2);
const bytes = (base64: string) => Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
const decode = (base64: string) =>
  new TextDecoder("utf-8", { fatal: true }).decode(bytes(base64.replace(/\s/g, "")));

const PLAIN = [
  "From",
  "To",
  "Subject",
  "Date",
  "Message-ID",
  "MIME-Version",
  "Content-Type",
  "Content-Transfer-Encoding"
];

describe("buildTestMessage", () => {
  it("builds a plain message, every line ended by CRLF", () => {
    const raw = buildTestMessage(base);
    expect(names(raw)).toEqual(PLAIN);
    expect(header(raw, "Subject")).toBe("Invoice 42");
    expect(header(raw, "Date")).toBe("Wed, 23 Dec 2026 10:00:00 +0000");
    expect(header(raw, "Message-ID")).toBe("<0-1@test.oxygen.invalid>");
    expect(decode(split(raw).body)).toBe("Hello");
    expect(raw.replaceAll("\r\n", "")).not.toMatch(/[\r\n]/);
  });

  it.each(["\r\n", "\n", "\r", "\u2028", "\u0085", "\0\n"])(
    "lets no value add a header or end them (%j)",
    (br) => {
      const evil = `x${br}Bcc: all@vendor.test${br}${br}body`;
      const raw = buildTestMessage({
        ...base,
        subject: evil,
        from: `a@b.test${br}Bcc: all@vendor.test`,
        to: `c@d.test${br}Bcc: all@vendor.test`
      });
      expect(names(raw)).toEqual(PLAIN);
      expect(raw).not.toMatch(/^Bcc:/m);
      expect(header(raw, "Subject")).toBe("x Bcc: all@vendor.test body");
      expect(decode(split(raw).body)).toBe("Hello");
    }
  );

  it("encodes a subject that is not ASCII, whole characters to a word", () => {
    const subject = `Hóa đơn ${"数量📦".repeat(12)}`;
    const raw = buildTestMessage({ ...base, subject });
    const words = header(raw, "Subject")?.split(" ") ?? [];
    expect(words.length).toBeGreaterThan(1);
    const texts = words.map((word) => {
      expect(word.length).toBeLessThanOrEqual(75);
      const [, base64] = /^=\?UTF-8\?B\?(.+)\?=$/.exec(word) ?? [];
      return decode(base64);
    });
    expect(texts.join("")).toBe(subject);
  });

  it("encodes a subject that looks encoded already, so it arrives as typed", () => {
    const subject = "=?UTF-8?B?SGk=?=";
    const raw = buildTestMessage({ ...base, subject });
    expect(header(raw, "Subject")).toBe(`=?UTF-8?B?${btoa(subject)}?=`);
  });

  it("carries text in any language, in lines a mail server takes", () => {
    const text = "Xin chào\n--oxygen-test-0-1--\n".repeat(200);
    const { body } = split(buildTestMessage({ ...base, text }));
    expect(Math.max(...body.split("\r\n").map((line) => line.length))).toBe(76);
    expect(decode(body)).toBe(text);
  });

  describe("with a file", () => {
    const content = Uint8Array.from({ length: 70_000 }, (_, i) => (i * 7) % 256);
    const withFile = (name: string, type = "application/pdf") =>
      buildTestMessage({ ...base, file: { name, type, bytes: content } });
    /** The parts between the boundaries, each split into its headers and body. */
    const parts = (raw: string) => {
      const [, boundary] = /boundary="(.+)"/.exec(raw) ?? [];
      const pieces = split(raw).body.split(`--${boundary}`);
      expect(pieces[0]).toBe("");
      expect(pieces.at(-1)).toBe("--\r\n");
      return pieces.slice(1, -1).map((piece) => split(piece.replace(/^\r\n/, "")));
    };

    it("puts the text and the exact bytes in two parts", () => {
      const raw = withFile("in voice.pdf");
      expect(header(raw, "Content-Type")).toBe('multipart/mixed; boundary="oxygen-test-0-1"');
      const [text, file, ...rest] = parts(raw);
      expect(rest).toEqual([]);
      expect(decode(text.body)).toBe("Hello");
      expect(file.headers).toEqual([
        "Content-Type: application/pdf",
        'Content-Disposition: attachment; filename="in voice.pdf"',
        "Content-Transfer-Encoding: base64"
      ]);
      expect(bytes(file.body.replace(/\s/g, ""))).toEqual(content);
    });

    it("lets neither the name nor the type add a header or a parameter", () => {
      const [, file] = parts(withFile('a"; x="\r\nBcc: y.pdf', "text/html\r\nBcc: z"));
      expect(file.headers).toEqual([
        "Content-Type: application/octet-stream",
        'Content-Disposition: attachment; filename="a_; x=_ Bcc: y.pdf"',
        "Content-Transfer-Encoding: base64"
      ]);
    });

    it("keeps a name that is not ASCII", () => {
      const [, file] = parts(withFile("hóa đơn (1).pdf"));
      const [, encoded] = /filename\*=UTF-8''(\S+)$/.exec(file.headers[1]) ?? [];
      expect(encoded).toMatch(/^[\w.%-]+$/);
      expect(decodeURIComponent(encoded)).toBe("hóa đơn (1).pdf");
    });
  });
});

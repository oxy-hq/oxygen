/**
 * A small RFC 822 message, built in the browser for "Send a test". Pure.
 *
 * Every body part is base64, so no line of it can be read as a header or a boundary, and
 * every header value is cleaned of line breaks, so a subject cannot add a header.
 */

export type TestFile = { name: string; type: string; bytes: Uint8Array };

export type TestMessage = {
  from: string;
  to: string;
  subject: string;
  text: string;
  file?: TestFile;
  /** Unique per message: the server delivers one message id once. */
  id: string;
  date: Date;
};

/** The most bytes the server takes for one message. */
export const MAX_TEST_BYTES = 30 * 1024 * 1024;

const CRLF = "\r\n";
/** A multiple of 57 bytes, so a chunk ends on a whole 76-character line of base64. */
const CHUNK = 57 * 512;
/** An encoded word is at most 75 characters, 12 of them its wrapper: 45 bytes of text. */
const WORD_BYTES = 45;

const utf8 = (text: string) => new TextEncoder().encode(text);

const base64 = (bytes: Uint8Array): string => {
  let out = "";
  for (let at = 0; at < bytes.length; at += CHUNK) {
    out += btoa(String.fromCharCode(...bytes.subarray(at, at + CHUNK)));
  }
  return out;
};

const base64Lines = (bytes: Uint8Array): string =>
  (base64(bytes).match(/.{1,76}/g) ?? []).join(CRLF);

/** One line of plain text: control characters, line breaks first among them, become a space. */
const oneLine = (value: string): string =>
  // biome-ignore lint/suspicious/noControlCharactersInRegex: they are what is removed
  value.replace(/[\u0000-\u001f\u007f\u0085\u2028\u2029]+/g, " ").trim();

/** Printable ASCII only. Asked of a value `oneLine` has cleaned. */
const isAscii = (value: string): boolean => /^[ -~]*$/.test(value);

/** RFC 2047 encoded words, split between characters, never inside one. */
const encodedWords = (value: string): string => {
  const words: string[] = [];
  let word = "";
  for (const char of value) {
    if (word && utf8(word + char).length > WORD_BYTES) {
      words.push(word);
      word = "";
    }
    word += char;
  }
  words.push(word);
  return words.map((w) => `=?UTF-8?B?${base64(utf8(w))}?=`).join(`${CRLF} `);
};

/** A subject as a header carries it. A long one is encoded too, which folds it. */
const headerText = (value: string): string => {
  const clean = oneLine(value);
  return isAscii(clean) && clean.length <= 200 && !clean.includes("=?")
    ? clean
    : encodedWords(clean);
};

/** `filename="a.pdf"`, or RFC 2231's `filename*` when the name is not ASCII. */
const filename = (name: string): string => {
  const clean = oneLine(name) || "file";
  if (isAscii(clean)) return `filename="${clean.replace(/["\\]/g, "_")}"`;
  const encoded = encodeURIComponent(clean).replace(
    /['()*!]/g,
    (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`
  );
  return `filename*=UTF-8''${encoded}`;
};

const mediaType = (type: string): string =>
  /^[\w.+-]+\/[\w.+-]+$/.test(type) ? type : "application/octet-stream";

const textPart = (text: string): string[] => [
  "Content-Type: text/plain; charset=utf-8",
  "Content-Transfer-Encoding: base64",
  "",
  base64Lines(utf8(text))
];

const filePart = (file: TestFile): string[] => [
  `Content-Type: ${mediaType(file.type)}`,
  `Content-Disposition: attachment; ${filename(file.name)}`,
  "Content-Transfer-Encoding: base64",
  "",
  base64Lines(file.bytes)
];

const withFile = (message: TestMessage, file: TestFile): string[] => {
  // No line of base64 starts with "--", so the boundary cannot appear inside a part.
  const boundary = `oxygen-test-${message.id}`;
  return [
    `Content-Type: multipart/mixed; boundary="${boundary}"`,
    "",
    `--${boundary}`,
    ...textPart(message.text),
    `--${boundary}`,
    ...filePart(file),
    `--${boundary}--`
  ];
};

/**
 * A new message's id: 128 random bits. Not `crypto.randomUUID`, which a browser
 * leaves out on a page served over plain HTTP, as a self-hosted `oxy serve` is.
 */
export const newMessageId = (): string =>
  [...crypto.getRandomValues(new Uint8Array(16))]
    .map((byte) => byte.toString(16).padStart(2, "0"))
    .join("");

export const buildTestMessage = (message: TestMessage): string =>
  [
    `From: ${oneLine(message.from)}`,
    `To: ${oneLine(message.to)}`,
    `Subject: ${headerText(message.subject)}`,
    `Date: ${message.date.toUTCString().replace("GMT", "+0000")}`,
    `Message-ID: <${message.id}@test.oxygen.invalid>`,
    "MIME-Version: 1.0",
    ...(message.file ? withFile(message, message.file) : textPart(message.text)),
    ""
  ].join(CRLF);

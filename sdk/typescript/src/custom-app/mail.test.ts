import { describe, expect, it } from "vitest";
import { mailFromRequest, type OxyInboundMail, type OxyMailInput } from "./mail";

const MAIL: OxyInboundMail = {
  id: "m_01HX0000000000000000000000",
  to: "acme--receipts@in.example.com",
  from: "peter@acme.example",
  fromName: "Peter",
  subject: "Fwd: Your receipt",
  receivedAt: "2026-12-22T10:00:00Z",
  text: { key: "mail/m_01HX/body.txt", size: 812 },
  html: null,
  attachments: [
    {
      key: "mail/m_01HX/1-receipt.pdf",
      name: "receipt.pdf",
      contentType: "application/pdf",
      size: 48211
    }
  ],
  skipped: [
    { name: "video.mov", contentType: "video/quicktime", size: 9_000_000, reason: "too_large" }
  ],
  verdicts: { spf: "pass", dkim: "pass", dmarc: "pass", spam: "pass", virus: "pass" },
  test: false,
  releasedBy: null
};

const req = (body: string) => ({ method: "POST", headers: {}, body });

describe("mailFromRequest", () => {
  it("returns the mail of a mail-triggered run", () => {
    const input: OxyMailInput = { _trigger: "mail", mail: MAIL };
    expect(mailFromRequest(req(JSON.stringify(input)))).toEqual(MAIL);
  });

  it("keeps a null sender, which a released message with no From has", () => {
    const input: OxyMailInput = { _trigger: "mail", mail: { ...MAIL, from: null } };
    expect(mailFromRequest(req(JSON.stringify(input)))?.from).toBeNull();
  });

  it("is null for a schedule or webhook body", () => {
    expect(mailFromRequest(req('{"_trigger":"schedule"}'))).toBeNull();
    expect(mailFromRequest(req('{"_trigger":"webhook","mail":{"id":"x"}}'))).toBeNull();
    expect(mailFromRequest(req("{}"))).toBeNull();
  });

  it("is null when the trigger says mail but there is no mail object", () => {
    expect(mailFromRequest(req('{"_trigger":"mail"}'))).toBeNull();
    expect(mailFromRequest(req('{"_trigger":"mail","mail":"x"}'))).toBeNull();
    expect(mailFromRequest(req('{"_trigger":"mail","mail":[1]}'))).toBeNull();
  });

  it("never throws on a body that is not JSON, or not an object", () => {
    expect(mailFromRequest(req(""))).toBeNull();
    expect(mailFromRequest(req("not json {"))).toBeNull();
    expect(mailFromRequest(req("null"))).toBeNull();
    expect(mailFromRequest(req("[1,2]"))).toBeNull();
    expect(mailFromRequest(req("42"))).toBeNull();
  });
});

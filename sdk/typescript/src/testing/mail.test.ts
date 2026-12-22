import { describe, expect, it } from "vitest";
import { mailFromRequest } from "../custom-app/mail";
import { createTestContext } from "./context";
import { createMailRequest } from "./mail";

describe("createMailRequest", () => {
  it("builds a POST whose body is the run input, with defaults for what a test leaves out", () => {
    const req = createMailRequest({ subject: "Fwd: receipt", from: "peter@acme.example" });
    expect(req.method).toBe("POST");
    const body = JSON.parse(req.body);
    expect(body._trigger).toBe("mail");
    expect(body.mail.subject).toBe("Fwd: receipt");
    expect(body.mail.from).toBe("peter@acme.example");
    expect(body.mail.test).toBe(true);
    expect(body.mail.releasedBy).toBeNull();
    expect(body.mail.attachments).toEqual([]);
    expect(body.mail.skipped).toEqual([]);
    expect(body.mail.text).toBeNull();
    expect(body.mail.html).toBeNull();
    expect(body.mail.id).toMatch(/^m_/);
    expect(body.mail.verdicts).toEqual({
      spf: "not_checked",
      dkim: "not_checked",
      dmarc: "not_checked",
      spam: "not_checked",
      virus: "not_checked"
    });
  });

  it("carries a null sender, as a person-released message with no From has", () => {
    const mail = mailFromRequest(createMailRequest({ from: null }));
    expect(mail?.from).toBeNull();
  });

  it("round-trips through mailFromRequest, attachments included", () => {
    const attachments = [
      { key: "mail/m_1/1-a.pdf", name: "a.pdf", contentType: "application/pdf", size: 3 }
    ];
    const req = createMailRequest({ id: "m_1", attachments, test: false });
    const mail = mailFromRequest(req);
    expect(mail?.id).toBe("m_1");
    expect(mail?.attachments).toEqual(attachments);
    expect(mail?.test).toBe(false);
  });
});

describe("createTestContext mail address", () => {
  const manifest = {
    schemaVersion: 2,
    slug: "receipts",
    functions: { receive: { mail: {}, storage: { read: true } } }
  };

  it("carries ctx.mail.address when the test names one", () => {
    const t = createTestContext(manifest, {
      function: "receive",
      mailAddress: "acme--receipts@in.example.com"
    });
    expect(t.ctx.mail).toEqual({ address: "acme--receipts@in.example.com" });
  });

  it("leaves ctx.mail absent otherwise, as a deployment with no mail domain does", () => {
    expect(createTestContext(manifest, { function: "receive" }).ctx.mail).toBeUndefined();
  });
});

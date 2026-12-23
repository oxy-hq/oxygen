import { AxiosError } from "axios";
import { describe, expect, it } from "vitest";
import {
  blockedReason,
  deliveryNote,
  domainPattern,
  mailChecks,
  mailReason,
  messageState,
  refusalMessage,
  releaseNote,
  takesMail
} from "./mailModel";

const refused = (data: unknown) =>
  new AxiosError("Request failed", "ERR_BAD_REQUEST", undefined, undefined, {
    data,
    status: 422,
    statusText: "",
    headers: {},
    config: {} as never
  });

describe("mailReason", () => {
  it("has a plain phrase for every reason", () => {
    expect(mailReason("sender_not_allowed")).toBe("Sender is not on the list");
    expect(mailReason("spam")).toBe("Marked as spam");
    expect(mailReason("dmarc")).toBe("Sender could not be verified");
    expect(mailReason("storage_full")).toBe("App storage is full");
    expect(mailReason("paused")).toBe("Arrived while paused");
    expect(mailReason("ambiguous_sender")).toBe("Names more than one sender");
    expect(mailReason("not_scanned")).toBe("Virus scan did not finish");
    expect(mailReason("rate_limited")).toBe("Too many messages this hour");
    expect(mailReason("virus")).toBe("Has a virus");
    expect(mailReason("held_full")).toBe("Too much mail is already held");
    expect(mailReason("unreadable")).toBe("Could not be read");
    expect(mailReason("no_function")).toBe("No function took mail then");
  });

  it("shows a reason it does not know as it was sent", () => {
    expect(mailReason("something_new")).toBe("something_new");
  });
});

describe("messageState", () => {
  it("gives a reason for everything the function did not get, and colour only to trouble", () => {
    expect(messageState({ state: "delivered", reason: null })).toEqual({
      label: "Delivered",
      tone: "ok",
      why: null
    });
    expect(messageState({ state: "running", reason: null }).why).toBeNull();
    expect(messageState({ state: "held", reason: "spam" })).toEqual({
      label: "Held",
      tone: "warn",
      why: "Marked as spam"
    });
    expect(messageState({ state: "failed", reason: null })).toEqual({
      label: "Failed",
      tone: "danger",
      why: "The function failed"
    });
    expect(messageState({ state: "expired", reason: null }).why).toBe(
      "Held for 30 days, then deleted"
    );
    expect(messageState({ state: "discarded", reason: null }).why).toBe("A person discarded it");
  });
});

describe("mailChecks", () => {
  it("takes an unclear answer as not passed, and one that never ran as neither", () => {
    const checks = mailChecks({
      dmarc: "fail",
      spf: "gray",
      dkim: "pass",
      spam: "not_checked",
      virus: "pass"
    });
    expect(checks.map((c) => `${c.label} ${c.result}`)).toEqual([
      "Sender not passed",
      "SPF not passed",
      "DKIM passed",
      "Spam not checked",
      "Virus passed"
    ]);
    expect(checks.filter((c) => c.bad).map((c) => c.id)).toEqual(["dmarc", "spf"]);
  });
});

describe("domainPattern", () => {
  it("is everyone at the address's domain, when there is one", () => {
    expect(domainPattern("ap@vendor.test")).toBe("*@vendor.test");
    expect(domainPattern('"a@b"@vendor.test')).toBe("*@vendor.test");
    expect(domainPattern("nobody")).toBeNull();
    expect(domainPattern("nobody@")).toBeNull();
  });
});

describe("blockedReason", () => {
  it.each(["blocked_type", "archive_too_large", "too_large", "too_many", "not_scanned"])(
    "has a plain phrase for %s",
    (code) => expect(blockedReason(code)).not.toContain("_")
  );
});

describe("refusalMessage", () => {
  it("shows the server's sentence, never its code", () => {
    const body = { error: "public_domain", message: "allow the exact address instead" };
    expect(refusalMessage(refused(body), "No")).toBe("allow the exact address instead");
    const moved = { error: "not_held", message: "no held message m_01HX" };
    expect(refusalMessage(refused(moved), "No")).toBe("No longer held.");
    expect(refusalMessage(refused("<html>"), "Couldn't add it.")).toBe("Couldn't add it.");
    expect(refusalMessage(new Error("Network Error"), "No")).toBe("No");
  });
});

describe("releaseNote", () => {
  it("says released only when the function was queued", () => {
    expect(releaseNote({ id: "m_1", outcome: "delivered" })).toEqual({
      released: true,
      text: "Released"
    });
  });

  it("says why a message is still held or gone", () => {
    expect(releaseNote({ id: "m_1", outcome: "held", reason: "spam" })).toEqual({
      released: false,
      text: "Still held: marked as spam"
    });
    expect(releaseNote({ id: null, outcome: "paused" }).text).toBe("Still held: the app is paused");
    expect(releaseNote({ id: null, outcome: "no_such_address" }).released).toBe(false);
    expect(releaseNote({ id: "m_1", outcome: "dropped", reason: "virus" }).text).toBe(
      "Dropped: has a virus"
    );
  });
});

describe("deliveryNote", () => {
  it("says what a test came to", () => {
    const note = (answer: Parameters<typeof deliveryNote>[0]) => deliveryNote(answer, "receive");
    expect(note({ id: "m", outcome: "delivered" })).toBe("Delivered. receive is running.");
    expect(note({ id: "m", outcome: "held", reason: "sender_not_allowed" })).toBe(
      "Held: sender is not on the list."
    );
    expect(note({ id: "m", outcome: "dropped", reason: "held_full" })).toBe(
      "Rejected: too much mail is already held."
    );
    expect(note({ id: null, outcome: "paused" })).toBe("Not delivered: the app is paused.");
    expect(deliveryNote({ id: "m", outcome: "delivered" }, null)).toBe(
      "Delivered. The function is running."
    );
  });
});

describe("takesMail", () => {
  it("is true when a function of the build has a mail block", () => {
    expect(takesMail(undefined)).toBe(false);
    expect(takesMail([{ mail: null }, {}])).toBe(false);
    expect(takesMail([{}, { mail: { allow_from: [] } }])).toBe(true);
  });
});

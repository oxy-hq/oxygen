import { AxiosError } from "axios";
import { describe, expect, it } from "vitest";
import { failedChecks, holdReason, refusalMessage, releaseNote, takesMail } from "./mailModel";

const refused = (data: unknown) =>
  new AxiosError("Request failed", "ERR_BAD_REQUEST", undefined, undefined, {
    data,
    status: 422,
    statusText: "",
    headers: {},
    config: {} as never
  });

describe("holdReason", () => {
  it("has a plain phrase for every reason", () => {
    expect(holdReason("sender_not_allowed")).toBe("Sender is not on the list");
    expect(holdReason("spam")).toBe("Marked as spam");
    expect(holdReason("dmarc")).toBe("Sender could not be verified");
    expect(holdReason("storage_full")).toBe("App storage is full");
    expect(holdReason("paused")).toBe("Arrived while paused");
    expect(holdReason("ambiguous_sender")).toBe("Names more than one sender");
    expect(holdReason("not_scanned")).toBe("Virus scan did not finish");
    expect(holdReason("rate_limited")).toBe("Too many messages this hour");
  });
});

describe("failedChecks", () => {
  const passed = { spf: "pass", dkim: "pass", dmarc: "pass", spam: "pass", virus: "pass" } as const;

  it("names every check a message did not pass, not only the one it is held for", () => {
    expect(failedChecks({ ...passed, dmarc: "fail", spam: "fail" })).toBe(
      "Not passed: sender, spam"
    );
    expect(failedChecks({ ...passed, virus: "gray" })).toBe("Not passed: virus");
  });

  it("says nothing when all passed, or when none ran", () => {
    expect(failedChecks({ ...passed, spf: "fail" })).toBeNull();
    const none = "not_checked" as const;
    expect(
      failedChecks({ spf: none, dkim: none, dmarc: none, spam: none, virus: none })
    ).toBeNull();
  });
});

describe("refusalMessage", () => {
  it("shows the server's sentence, never its code", () => {
    const body = { error: "public_domain", message: "allow the exact address instead" };
    expect(refusalMessage(refused(body), "No")).toBe("allow the exact address instead");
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
    expect(releaseNote({ id: null, outcome: "paused" }).text).toBe(
      "The app is paused, so the message stays held"
    );
    expect(releaseNote({ id: null, outcome: "no_such_address" }).released).toBe(false);
    expect(releaseNote({ id: "m_1", outcome: "dropped", reason: "virus" }).text).toBe(
      "Dropped: the message has a virus"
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

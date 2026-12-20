import { describe, expect, it } from "vitest";
import {
  agoLabel,
  choiceFromExpiry,
  expiryError,
  expiryLabel,
  isStaleGrant,
  lastSeenAt,
  lastSeenLabel,
  NO_EXPIRY,
  resolveExpiry
} from "./grantTiming";

// Pinned: every assertion is relative to this instant, never the wall clock.
const NOW = new Date("2026-12-20T12:00:00.000Z");
const daysFromNow = (n: number) => new Date(NOW.getTime() + n * 86_400_000).toISOString();

describe("resolveExpiry", () => {
  it("sends null for no expiry, which is also how an expiry is cleared", () => {
    expect(resolveExpiry(NO_EXPIRY, NOW)).toBeNull();
  });

  it("adds the preset's days to now", () => {
    expect(resolveExpiry({ preset: "7", date: "" }, NOW)).toBe(daysFromNow(7));
    expect(resolveExpiry({ preset: "90", date: "" }, NOW)).toBe(daysFromNow(90));
  });

  it("holds a typed date through the end of that local day", () => {
    const sent = resolveExpiry({ preset: "date", date: "2027-01-05" }, NOW);
    expect(sent).toBe(new Date(2027, 0, 5, 23, 59, 59).toISOString());
  });

  it("sends nothing for a date that is not one", () => {
    expect(resolveExpiry({ preset: "date", date: "" }, NOW)).toBeNull();
  });
});

describe("expiryError", () => {
  it("refuses a past or missing date and nothing else", () => {
    expect(expiryError({ preset: "date", date: "2020-01-01" }, NOW)).toBe("That date has passed.");
    expect(expiryError({ preset: "date", date: "" }, NOW)).toBe("Pick a date.");
    expect(expiryError({ preset: "date", date: "2027-01-05" }, NOW)).toBeNull();
    expect(expiryError({ preset: "30", date: "" }, NOW)).toBeNull();
  });
});

describe("choiceFromExpiry", () => {
  it("starts an edit from the stored expiry, and a grant without one from None", () => {
    expect(choiceFromExpiry(null)).toEqual(NO_EXPIRY);
    expect(choiceFromExpiry(undefined)).toEqual(NO_EXPIRY);
    const stored = new Date(2027, 2, 9, 23, 59, 59).toISOString();
    expect(choiceFromExpiry(stored)).toEqual({ preset: "date", date: "2027-03-09", stored });
  });

  it("keeps a stored end the operator did not touch, to the second", () => {
    // Made with "7 days" in the afternoon: its day's last second is hours later.
    const stored = "2027-03-09T14:03:00.000Z";
    const untouched = choiceFromExpiry(stored);
    expect(resolveExpiry(untouched, NOW)).toBeUndefined();
    // Typing the same day is a choice, and sends that day's end.
    const retyped = { preset: untouched.preset, date: untouched.date };
    expect(resolveExpiry(retyped, NOW)).toBe(new Date(2027, 2, 9, 23, 59, 59).toISOString());
  });

  it("does not call an untouched end that has passed an error", () => {
    expect(expiryError(choiceFromExpiry("2020-01-01T10:00:00.000Z"), NOW)).toBeNull();
  });
});

describe("expiryLabel", () => {
  it("reads a missing expiry as a dash", () => {
    expect(expiryLabel(null, false, NOW)).toEqual({ state: "none", text: "—" });
    expect(expiryLabel(undefined, undefined, NOW)).toEqual({ state: "none", text: "—" });
  });

  it("counts whole days up, and says so inside the last day", () => {
    expect(expiryLabel(daysFromNow(12), false, NOW).text).toBe("in 12 days");
    expect(expiryLabel(daysFromNow(1), false, NOW).text).toBe("in 1 day");
    expect(expiryLabel(new Date(NOW.getTime() + 3_600_000).toISOString(), false, NOW).text).toBe(
      "in under a day"
    );
  });

  it("trusts the server's expired flag over the browser's clock", () => {
    expect(expiryLabel(daysFromNow(5), true, NOW)).toEqual({ state: "expired", text: "Expired" });
    expect(expiryLabel(daysFromNow(-1), false, NOW).state).toBe("expired");
  });
});

describe("last seen", () => {
  it("takes the later of the sign-in and the console action", () => {
    expect(lastSeenAt(daysFromNow(-10), daysFromNow(-3))).toBe(daysFromNow(-3));
    expect(lastSeenAt(daysFromNow(-1), daysFromNow(-8))).toBe(daysFromNow(-1));
    expect(lastSeenAt(null, daysFromNow(-2))).toBe(daysFromNow(-2));
    expect(lastSeenAt(null, null)).toBeNull();
  });

  it("says never signed in when both are absent, and ages the rest", () => {
    expect(lastSeenLabel(null, null, NOW)).toBe("never signed in");
    expect(lastSeenLabel(daysFromNow(-3), null, NOW)).toBe("3 days ago");
    expect(agoLabel(daysFromNow(0), NOW)).toBe("today");
  });
});

describe("isStaleGrant", () => {
  const made = daysFromNow(-400);

  it("flags 90 days without a sign-in or an action, and not 89", () => {
    expect(isStaleGrant(daysFromNow(-90), null, made, NOW)).toBe(true);
    expect(isStaleGrant(daysFromNow(-89), null, made, NOW)).toBe(false);
  });

  it("lets a recent action keep a long-ago sign-in fresh", () => {
    expect(isStaleGrant(daysFromNow(-200), daysFromNow(-5), made, NOW)).toBe(false);
  });

  it("counts a holder who never signed in from when the grant was made", () => {
    expect(isStaleGrant(null, null, daysFromNow(-120), NOW)).toBe(true);
    expect(isStaleGrant(null, null, daysFromNow(-2), NOW)).toBe(false);
  });
});

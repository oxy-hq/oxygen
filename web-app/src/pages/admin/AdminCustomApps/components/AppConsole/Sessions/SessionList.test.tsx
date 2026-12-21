// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { summary } from "./__tests__/fakeRrweb";
import { activeTime, personLabel, SessionList } from "./SessionList";

afterEach(cleanup);

describe("personLabel", () => {
  const pin = { userEmail: "", userId: "7b0c3f8e-0000-4000-8000-000000000001" };

  it("names a person by email, else by name, else by the start of their id", () => {
    expect(personLabel({ ...pin, userEmail: "ana@acme.test", userName: "Ana" })).toBe(
      "ana@acme.test"
    );
    expect(personLabel({ ...pin, userName: "Jadee Magana" })).toBe("Jadee Magana");
    expect(personLabel({ ...pin, userName: "" })).toBe("No email · 7b0c3f8e");
    expect(personLabel(pin)).toBe("No email · 7b0c3f8e");
  });
});

describe("activeTime", () => {
  it("is the time on screen when the server measured it, else the whole span", () => {
    expect(activeTime({ durationMs: 3_192_000, activeMs: 1_560_000 })).toBe(1_560_000);
    expect(activeTime({ durationMs: 252_000 })).toBe(252_000);
  });
});

describe("SessionList", () => {
  it("tells two PIN workers apart by name, and gives each the time they used the app", () => {
    const jadee = summary({
      recordingId: "jadee",
      userEmail: "",
      userName: "Jadee Magana",
      durationMs: 3_192_000,
      activeMs: 1_560_000
    });
    const nathaniel = summary({
      recordingId: "nathaniel",
      userEmail: "",
      userName: "Nathaniel de la Torre"
    });
    render(
      <SessionList
        replays={[jadee, nathaniel]}
        selected={null}
        onSelect={() => {}}
        versionOf={() => null}
      />
    );
    const row = screen.getByTestId("admin-app-sessions-row-jadee");
    expect(within(row).getByText("Jadee Magana")).toBeInTheDocument();
    // 26 minutes on screen, not the 53 the recording spans.
    expect(within(row).getByText("26:00")).toBeInTheDocument();
    expect(within(row).queryByText("53:12")).toBeNull();
    expect(
      within(screen.getByTestId("admin-app-sessions-row-nathaniel")).getByText(
        "Nathaniel de la Torre"
      )
    ).toBeInTheDocument();
  });
});

// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { NO_REPLAY_FILTERS, type ReplayFacets } from "@/services/api/appReplays";
import { RecordingFilters } from "./RecordingFilters";

// Radix's Select reaches for pointer capture and scrollIntoView, which jsdom lacks.
beforeAll(() => {
  Element.prototype.hasPointerCapture ??= () => false;
  Element.prototype.setPointerCapture ??= () => {};
  Element.prototype.releasePointerCapture ??= () => {};
  Element.prototype.scrollIntoView ??= () => {};
});

afterEach(cleanup);

const facets = (people: ReplayFacets["people"]): ReplayFacets => ({
  people,
  screens: [],
  devices: [],
  versions: [],
  tags: []
});

const personOptions = async (people: ReplayFacets["people"]) => {
  render(
    <RecordingFilters
      facets={facets(people)}
      value={NO_REPLAY_FILTERS}
      onChange={() => {}}
      versionOf={() => null}
    />
  );
  await userEvent.click(screen.getByTestId("admin-app-sessions-filter-userId"));
  return (await screen.findAllByRole("option")).map((o) => o.textContent);
};

describe("RecordingFilters: Person", () => {
  it("names people by the label the server sends: an email, or a PIN worker's name", async () => {
    expect(
      await personOptions([
        { value: "u-ana", label: "ana@acme.test", sessions: 2 },
        { value: "u-jadee", label: "Jadee Magana", sessions: 5 }
      ])
    ).toEqual(["Anyone", "ana@acme.test · 2", "Jadee Magana · 5"]);
  });

  it("tells apart two people with neither email nor name by the start of their id", async () => {
    expect(
      await personOptions([
        { value: "7b0c3f8e-0000-4000-8000-000000000001", label: "", sessions: 5 },
        { value: "a1b2c3d4-0000-4000-8000-000000000002", label: "", sessions: 5 }
      ])
    ).toEqual(["Anyone", "No email · 7b0c3f8e · 5", "No email · a1b2c3d4 · 5"]);
  });
});

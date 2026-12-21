// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { FormField } from "@/services/api/appForms";
import { FieldsTable } from "./FieldsTable";

const field = (name: string, sessions: number, dropOffs = 0): FormField => ({
  field: name,
  sessions,
  medianMs: 1000,
  leftBlank: 0,
  refilled: 0,
  dropOffs,
  reachedMs: 0
});

/** A field's row as its cells read: field, reached, time, left blank, came back[, gave up]. */
const cells = (name: string) =>
  within(screen.getByTestId(`admin-app-form-field-${name}`))
    .getAllByRole("cell")
    .map((c) => c.textContent);

/** The width of the bar under a share, in the row of `name`, column `column`. */
const barWidth = (name: string, column: number) =>
  (
    within(screen.getByTestId(`admin-app-form-field-${name}`))
      .getAllByRole("cell")
      [column].querySelector("span > span") as HTMLElement
  ).style.width;

afterEach(() => cleanup());

describe("FieldsTable", () => {
  // Ten sessions start the form: six touch only Search, four only Note. The busiest
  // field is not the number that started it.
  it("reads Reached as a share of the sessions that started the form", () => {
    render(
      <FieldsTable fields={[field("Search", 6), field("Note", 4, 4)]} started={10} submitSignal />
    );
    expect(cells("Search")[1]).toBe("60%");
    expect(cells("Note")[1]).toBe("40%");
    expect(barWidth("Search", 1)).toBe("60%");
    expect(barWidth("Note", 5)).toBe("40%");
  });

  it("never reads a field as reached by more sessions than started the form", () => {
    render(<FieldsTable fields={[field("Search", 6)]} started={4} submitSignal />);
    expect(cells("Search")[1]).toBe("100%");
  });

  it("leaves out who gave up when nothing on the screen says a form was done", () => {
    render(<FieldsTable fields={[field("Note", 1, 1)]} started={1} submitSignal={false} />);
    expect(screen.queryByRole("columnheader", { name: "Gave up here" })).toBeNull();
    expect(cells("Note")).toHaveLength(5);
    // Positive control: the same field on a screen that says when a form is done.
    cleanup();
    render(<FieldsTable fields={[field("Note", 1, 1)]} started={1} submitSignal />);
    expect(screen.getByRole("columnheader", { name: "Gave up here" })).toBeInTheDocument();
    expect(cells("Note")).toHaveLength(6);
  });
});

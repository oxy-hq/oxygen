// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { HeatmapElement } from "@/services/api/appHeatmaps";
import { ElementsTable } from "./ElementsTable";

const row = (element: string) => screen.getByText(element).closest("tr") as HTMLTableRowElement;

afterEach(() => cleanup());

describe("ElementsTable", () => {
  // The keypad is counted over every region, so the table and the map used to disagree
  // with nothing saying why.
  it("marks the clicks of an element that are not on the map", () => {
    const elements: HeatmapElement[] = [
      { element: "div.keypad>button", clicks: 267, sessions: 4, drawnClicks: 200 },
      { element: "nav.tabs>a", clicks: 40, sessions: 3, drawnClicks: 0 },
      { element: "main>button#save", clicks: 12, sessions: 2, drawnClicks: 12 },
      { element: "main>button#old", clicks: 5, sessions: 1 }
    ];
    render(<ElementsTable elements={elements} />);
    expect(
      within(row("div.keypad>button")).getByTestId("admin-app-heatmap-element-undrawn").textContent
    ).toBe("67 not on the map");
    expect(
      within(row("nav.tabs>a")).getByTestId("admin-app-heatmap-element-undrawn").textContent
    ).toBe("Not on the map");
    expect(
      within(row("main>button#save")).queryByTestId("admin-app-heatmap-element-undrawn")
    ).toBeNull();
    expect(
      within(row("main>button#old")).queryByTestId("admin-app-heatmap-element-undrawn")
    ).toBeNull();
  });
});

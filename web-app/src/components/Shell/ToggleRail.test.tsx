// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ToggleRail } from "./ToggleRail";

afterEach(cleanup);

function renderClosed(onSelect: () => void) {
  render(
    <ToggleRail
      open={false}
      onToggle={() => {}}
      logo={<span />}
      name='Admin'
      groups={[
        [
          {
            key: "audit",
            label: "Audit log",
            testId: "rail-audit",
            letter: "A",
            href: "/admin/audit",
            onSelect
          }
        ]
      ]}
    />
  );
  return screen.getByTestId("rail-audit");
}

describe("ToggleRail", () => {
  /// A closed rail names each entry in a hint. An in-page link's click is marked
  /// handled, which makes Radix's trigger skip its close on click: Enter on a focused
  /// entry moved the page and left the hint over it.
  it("takes the hint away when a focused in-page entry is picked from the keyboard", () => {
    const onSelect = vi.fn();
    const entry = renderClosed(onSelect);
    fireEvent.focus(entry);
    expect(screen.getByRole("tooltip")).toHaveTextContent("Audit log");
    // Enter on a link is a click with no pointer before it.
    fireEvent.click(entry);
    expect(onSelect).toHaveBeenCalledOnce();
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  /// The count's words are in the row's hidden label; the drawn count is decoration,
  /// or a screen reader reads the number twice.
  it("says an entry's attention once", () => {
    render(
      <ToggleRail
        open
        onToggle={() => {}}
        logo={<span />}
        name='Admin'
        groups={[
          [
            {
              key: "health",
              label: "Workspace health",
              testId: "rail-health",
              letter: "W",
              onSelect: () => {},
              attention: {
                count: 1,
                tone: { tag: "tag", dot: "dot" },
                label: "1 workspace needs attention",
                testId: "health-count"
              }
            }
          ]
        ]}
      />
    );
    expect(screen.getByTestId("rail-health")).toHaveAccessibleName(
      "Workspace health, 1 workspace needs attention"
    );
    expect(screen.getByTestId("health-count")).toHaveAttribute("aria-hidden", "true");
  });
});

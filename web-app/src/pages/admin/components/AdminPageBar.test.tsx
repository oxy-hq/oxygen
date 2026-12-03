// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { type ReactNode, useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { AdminPageBar, AdminPageBarTargetProvider } from "./AdminPageBar";

afterEach(() => {
  cleanup();
  document.body.innerHTML = "";
});

function makeSlot() {
  const slot = document.createElement("div");
  document.body.appendChild(slot);
  return slot;
}

/** Stands in for `CreateOrgDialog`: open state and typed text held in the control. */
function StatefulControl() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type='button' onClick={() => setOpen(true)}>
        New org
      </button>
      {open ? <input aria-label='Org name' defaultValue='' /> : null}
    </>
  );
}

function Page({ target, children }: { target: HTMLElement | null; children: ReactNode }) {
  return (
    <AdminPageBarTargetProvider value={target}>
      <div data-testid='page'>
        <AdminPageBar summary='3 need attention' data-testid='bar'>
          {children}
        </AdminPageBar>
      </div>
    </AdminPageBarTargetProvider>
  );
}

describe("AdminPageBar", () => {
  it("draws its own row when the top bar has no room for it", () => {
    render(
      <Page target={null}>
        <button type='button'>New org</button>
      </Page>
    );
    const bar = screen.getByTestId("bar");
    expect(screen.getByTestId("page")).toContainElement(bar);
    expect(bar.closest("header")).not.toBeNull();
    expect(bar).toHaveTextContent("3 need attention");
    expect(bar).toContainElement(screen.getByRole("button", { name: "New org" }));
  });

  /// The point of the component: the 40px row under the top bar goes, and the same
  /// elements (and test ids) land in the top bar's slot instead.
  it("renders into the top bar's slot when it is given one", () => {
    const slot = makeSlot();
    render(
      <Page target={slot}>
        <button type='button'>New org</button>
      </Page>
    );
    const bar = screen.getByTestId("bar");
    expect(slot).toContainElement(bar);
    expect(screen.getByTestId("page")).not.toContainElement(bar);
    // The in-page row stays mounted, hidden, so the bar can move back without a remount.
    expect(screen.getByTestId("page").querySelector("header")).toHaveClass("hidden");
    expect(bar).toHaveTextContent("3 need attention");
  });

  /// Review F1 on #4925: the first cut rendered the two placements as two different
  /// elements, so every move remounted the controls, closing an open Create-org dialog
  /// and dropping what had been typed into it.
  it("keeps its controls' state and focus as it moves, both ways", () => {
    const slot = makeSlot();
    const { rerender } = render(
      <Page target={null}>
        <StatefulControl />
      </Page>
    );
    fireEvent.click(screen.getByRole("button", { name: "New org" }));
    const input = screen.getByRole("textbox", { name: "Org name" }) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "Acme" } });
    input.focus();

    rerender(
      <Page target={slot}>
        <StatefulControl />
      </Page>
    );
    expect(slot).toContainElement(screen.getByTestId("bar"));
    expect(screen.getByRole("textbox", { name: "Org name" })).toBe(input);
    expect(input.value).toBe("Acme");
    expect(document.activeElement).toBe(input);

    rerender(
      <Page target={null}>
        <StatefulControl />
      </Page>
    );
    expect(screen.getByTestId("page")).toContainElement(screen.getByTestId("bar"));
    expect(screen.getByRole("textbox", { name: "Org name" })).toBe(input);
    expect(input.value).toBe("Acme");
    expect(document.activeElement).toBe(input);
  });
});

// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { NavPart } from "../nav";
import { PartStack } from "./PartStack";
import { PartTabs } from "./PartTabs";

const route = vi.hoisted(() => ({
  tab: null as string | null,
  setTab: vi.fn((tab: string | null) => {
    route.tab = tab;
  })
}));
const gates = vi.hoisted(() => ({ parts: [] as NavPart[] }));

vi.mock("@/components/settings/useSettingsRoute", () => ({
  useSettingsRoute: () => ({ tab: route.tab, setTab: route.setTab })
}));
vi.mock("../useVisibleNavGroups", () => ({
  useVisibleParts: () => gates.parts
}));

const PEOPLE: NavPart[] = [
  { id: "members", label: "Members" },
  { id: "teams", label: "Teams" },
  { id: "app_access", label: "App access" }
];

const render3 = {
  members: () => <p>the roster</p>,
  teams: () => <p>the teams</p>,
  app_access: () => <p>who opens what</p>
};

beforeEach(() => {
  route.tab = null;
  route.setTab.mockClear();
  gates.parts = PEOPLE;
});
afterEach(cleanup);

describe("PartTabs", () => {
  it("opens the first part the viewer has when the address names none", () => {
    render(<PartTabs section='organization.members' render={render3} />);
    expect(screen.getByTestId("settings-tab-members")).toHaveAttribute("data-state", "active");
    expect(screen.getByText("the roster")).toBeInTheDocument();
    // Only the open tab is mounted, so a closed tab's admin reads never fire.
    expect(screen.queryByText("the teams")).not.toBeInTheDocument();
  });

  it("opens the part the address names, and writes a click back to the address", async () => {
    route.tab = "teams";
    const { rerender } = render(<PartTabs section='organization.members' render={render3} />);
    expect(screen.getByText("the teams")).toBeInTheDocument();
    await userEvent.click(screen.getByTestId("settings-tab-app_access"));
    expect(route.setTab).toHaveBeenCalledWith("app_access");
    rerender(<PartTabs section='organization.members' render={render3} />);
    expect(screen.getByText("who opens what")).toBeInTheDocument();
  });

  it("opens the part a view's tab id belongs to", () => {
    route.tab = "roles";
    render(
      <PartTabs
        section='organization.members'
        render={render3}
        partOf={(tab) => (tab === "roles" ? "app_access" : tab)}
      />
    );
    expect(screen.getByTestId("settings-tab-app_access")).toHaveAttribute("data-state", "active");
  });

  it("never draws a part the viewer's gates hid, even when the address names it", () => {
    gates.parts = [PEOPLE[0]];
    route.tab = "teams";
    render(<PartTabs section='organization.members' render={render3} />);
    expect(screen.getByText("the roster")).toBeInTheDocument();
    expect(screen.queryByText("the teams")).not.toBeInTheDocument();
    // One part is not a tab bar.
    expect(screen.queryByRole("tablist")).not.toBeInTheDocument();
  });

  it("draws a spinner, not a blank pane, while no part is known yet", () => {
    gates.parts = [];
    render(<PartTabs section='organization.members' render={render3} />);
    expect(screen.getByTestId("settings-section-loading")).toBeInTheDocument();
  });
});

describe("PartStack", () => {
  it("draws every part the viewer has, each under its heading", () => {
    gates.parts = [
      { id: "members", label: "Members" },
      { id: "teams", label: "Teams" }
    ];
    render(<PartStack section='organization.members' render={render3} />);
    expect(screen.getByRole("heading", { name: "Members" })).toBeInTheDocument();
    expect(screen.getByText("the roster")).toBeInTheDocument();
    expect(screen.getByText("the teams")).toBeInTheDocument();
    expect(screen.queryByText("who opens what")).not.toBeInTheDocument();
  });

  it("scrolls to the part the address names, after the page's own scroll to the top", async () => {
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = scrolled;
    route.tab = "teams";
    render(<PartStack section='organization.members' render={render3} />);
    // Not in the same commit: the page's arrival effect, which runs after this one, would
    // scroll the pane back to the top.
    expect(scrolled).not.toHaveBeenCalled();
    await waitFor(() => expect(scrolled).toHaveBeenCalledTimes(1));
    expect(scrolled.mock.contexts[0]).toBe(screen.getByTestId("settings-part-teams"));
  });
});

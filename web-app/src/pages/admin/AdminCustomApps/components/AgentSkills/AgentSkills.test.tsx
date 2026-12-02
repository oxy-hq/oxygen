// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { AgentSkillsButton } from ".";
import { INSTALL_METHODS } from "./installMethods";

afterEach(cleanup);
beforeEach(() => localStorage.clear());

describe("AgentSkillsButton", () => {
  it("opens every install method, each with its commands", async () => {
    render(<AgentSkillsButton />);
    await userEvent.click(screen.getByTestId("admin-agent-skills-button"));
    expect(screen.getByTestId("admin-agent-skills-install")).toBeTruthy();

    for (const method of INSTALL_METHODS) {
      await userEvent.click(screen.getByRole("tab", { name: method.label }));
      const panel = screen.getByTestId(`admin-agent-skills-method-${method.id}`);
      for (const command of method.commands) expect(panel.textContent).toContain(command);
    }
  });
});

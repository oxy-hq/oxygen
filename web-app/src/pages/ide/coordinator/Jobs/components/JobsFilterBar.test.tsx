// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { ScheduleTargetKind } from "@/types/schedule";
import { JOB_TYPE, targetKindToJobType } from "../../components/constants";
import { DEFAULT_JOB_FILTERS, JobsFilterBar } from "./JobsFilterBar";

vi.setConfig({ testTimeout: 20000 });

// Radix's Select reaches for pointer-capture and scrollIntoView, neither of
// which jsdom implements.
beforeAll(() => {
  Element.prototype.hasPointerCapture ??= () => false;
  Element.prototype.setPointerCapture ??= () => {};
  Element.prototype.releasePointerCapture ??= () => {};
  Element.prototype.scrollIntoView ??= () => {};
});

afterEach(() => cleanup());

const KINDS: ScheduleTargetKind[] = [
  "workflow",
  "airway",
  "agent",
  "monitor_scan",
  "health_eval",
  "preagg_cycle",
  "function"
];

describe("JobsFilterBar", () => {
  // The catalog lists jobs of every kind; a type filter that offers two of
  // them leaves the rest reachable only by search.
  it("offers a choice for every type a listed job can have, and picking one filters by it", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<JobsFilterBar value={DEFAULT_JOB_FILTERS} onChange={onChange} />);
    await user.click(screen.getAllByRole("combobox")[0]);
    const offered = (await screen.findAllByRole("option")).map((o) => o.textContent?.toLowerCase());
    for (const kind of KINDS) {
      expect(offered, kind).toContain(JOB_TYPE[targetKindToJobType(kind)].label.toLowerCase());
    }
    await user.click(screen.getByRole("option", { name: JOB_TYPE.function.label }));
    expect(onChange).toHaveBeenCalledWith({ ...DEFAULT_JOB_FILTERS, type: "function" });
  });

  it("turns System on and off, as the Runs page's filter does", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    const { rerender } = render(<JobsFilterBar value={DEFAULT_JOB_FILTERS} onChange={onChange} />);
    await user.click(screen.getByRole("button", { name: "System: off" }));
    expect(onChange).toHaveBeenLastCalledWith({ ...DEFAULT_JOB_FILTERS, includeSystem: true });
    rerender(
      <JobsFilterBar value={{ ...DEFAULT_JOB_FILTERS, includeSystem: true }} onChange={onChange} />
    );
    expect(screen.getByRole("button", { name: "System: on" })).toBeTruthy();
  });
});

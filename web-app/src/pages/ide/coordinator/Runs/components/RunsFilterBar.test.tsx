// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { JOB_TYPE, sourceTypeToJobType } from "../../components/constants";
import { DEFAULT_RUN_FILTERS, RunsFilterBar } from "./RunsFilterBar";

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

describe("RunsFilterBar", () => {
  // A function job's runs carry a Function badge in the list; the type filter
  // has to be able to pick them out.
  it("offers a choice for every type a run can be filed under", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<RunsFilterBar value={DEFAULT_RUN_FILTERS} onChange={onChange} />);
    await user.click(screen.getAllByRole("combobox")[1]);
    const offered = (await screen.findAllByRole("option")).map((o) => o.textContent);
    for (const source of ["analytics", "workflow", "airway", "monitor_scan", "app_function"]) {
      expect(offered, source).toContain(JOB_TYPE[sourceTypeToJobType(source)].short);
    }
    await user.click(screen.getByRole("option", { name: JOB_TYPE.function.short }));
    expect(onChange).toHaveBeenCalledWith({ ...DEFAULT_RUN_FILTERS, type: "function" });
  });
});

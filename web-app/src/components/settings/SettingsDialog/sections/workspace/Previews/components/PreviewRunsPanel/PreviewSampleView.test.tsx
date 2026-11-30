// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { formatDate } from "@/libs/utils/date";
import type { PreviewRunSample } from "@/types/workspace";
import PreviewSampleView from "./PreviewSampleView";

const sample = (over: Partial<PreviewRunSample> = {}): PreviewRunSample => ({
  pipeline: "quickbooks_northwind",
  dataset: "raw_quickbooks",
  // The server's `SampleWindow`: two RFC-3339 instants, `[from, to)`.
  window: { from: "2026-11-22T06:54:40.649Z", to: "2026-11-29T06:54:40.649Z" },
  resources: [],
  wall_clock_capped: false,
  preview_pipeline: null,
  tables: null,
  compared_with_live: null,
  verdict: null,
  findings: [],
  partial: false,
  partial_reason: null,
  record_error: null,
  ...over
});

afterEach(cleanup);

describe("PreviewSampleView", () => {
  it("prints the sample window as dates, not raw RFC-3339 strings", () => {
    render(<PreviewSampleView sample={sample()} />);
    const view = screen.getByTestId("preview-sample");
    expect(view).not.toHaveTextContent(/\d{4}-\d{2}-\d{2}T\d{2}:/);
    expect(view).toHaveTextContent(
      `${formatDate("2026-11-22T06:54:40.649Z")} → ${formatDate("2026-11-29T06:54:40.649Z")}`
    );
  });

  it("says so when the sample had no window", () => {
    render(<PreviewSampleView sample={sample({ window: null })} />);
    expect(screen.getByTestId("preview-sample")).toHaveTextContent("no window");
  });
});

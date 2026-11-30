// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { EltTableSummary, RunEventEntry } from "@/services/api/coordinator";
import { buildEltModel } from "./model";
import { EltTableInspector } from "./TableInspector";
import { EltTableRow } from "./TableRow";

afterEach(() => cleanup());

// What `GET …/runs/:id/tree` carries for an airway run: an event log of
// `{ seq, event_type, payload }` with no per-event time, and an `elt_tables`
// summary whose only wall-clock stamps are extract start/end and loaded-at.
const ev = (seq: number, event_type: string, payload: Record<string, unknown> = {}) => ({
  seq,
  event_type,
  payload
});
const EVENTS: RunEventEntry[] = [
  ev(1, "pipeline_plan", { pipeline_name: "toast_orders", resources: ["orders"] }),
  ev(2, "load_started"),
  ev(3, "extract_started", { table: "orders" }),
  ev(4, "extract_completed", { table: "orders", rows_extracted: 1200 }),
  ev(5, "normalize_started", { table: "orders" }),
  ev(6, "normalize_completed", { table: "orders", rows_normalized: 1200, child_tables: [] }),
  ev(7, "table_load_started", { table: "orders" }),
  ev(8, "table_loaded", { table: "orders", rows: 1200 })
];
const SUMMARY: EltTableSummary[] = [
  {
    table_name: "orders",
    rows_extracted: 1200,
    rows_loaded: 1200,
    status: "loaded",
    extract_started_at: "2026-11-29T13:30:00.000Z",
    extract_completed_at: "2026-11-29T13:30:04.200Z",
    loaded_at: "2026-11-29T13:30:09.000Z"
  }
];

describe("ELT table phases", () => {
  // Phase bars sit on `seq`. Read as milliseconds, one event apart printed
  // "1ms" for every phase of every table.
  it("prints a phase's duration only from wall-clock stamps, never from seq", () => {
    const model = buildEltModel(SUMMARY, EVENTS);
    const table = model.tables[0];
    render(
      <EltTableRow
        table={table}
        window={model.window}
        isSelected={false}
        hasSchemaChange={false}
        onClick={() => {}}
      />
    );
    const row = screen.getByTestId("elt-table-row");
    expect(row.textContent).toContain("extract4.2s");
    expect(row.textContent).not.toMatch(/\dms/);

    cleanup();
    render(<EltTableInspector table={table} schemaChanges={[]} />);
    const phases = screen.getAllByRole("listitem").map((li) => li.textContent);
    expect(phases).toEqual(["extract4.2s", "normalize—", "load—"]);
  });

  // The summary folds every attempt of a re-driven run, so its extract stamps
  // span both attempts while the bars show only the latest.
  it("leaves a re-driven run's extract untimed", () => {
    const redriven = [...EVENTS, ...EVENTS.slice(1).map((e) => ({ ...e, seq: e.seq + 10 }))];
    const extract = buildEltModel(SUMMARY, redriven).tables[0].extract;
    expect(extract?.completedAtMs).not.toBeNull();
    expect(extract?.durationMs).toBeNull();
  });

  // A server that writes each event's time into the log: every phase is timed from it, the
  // summary's extract stamps are not needed, and the bars sit on the wall clock.
  it("times every phase from the events' own times when the log carries them", () => {
    const at = (secs: number) => new Date(Date.UTC(2026, 10, 29, 13, 30, 0) + secs * 1000);
    const times = [0, 0, 0.5, 4.5, 4.6, 6.1, 6.2, 9.4];
    const timed = EVENTS.map((e, i) => ({ ...e, created_at: at(times[i]).toISOString() }));
    const model = buildEltModel(SUMMARY, timed);
    const { extract, normalize, load } = model.tables[0];
    expect([extract?.durationMs, normalize?.durationMs, load?.durationMs]).toEqual([
      4000, 1500, 3200
    ]);
    expect(model.window?.spanMs).toBe(8900);

    render(<EltTableInspector table={model.tables[0]} schemaChanges={[]} />);
    const phases = screen.getAllByRole("listitem").map((li) => li.textContent);
    expect(phases).toEqual(["extract4.0s", "normalize1.5s", "load3.2s"]);
  });

  it("keeps to seq when any event lacks a time", () => {
    const partial = EVENTS.map((e, i) =>
      i === 4 ? e : { ...e, created_at: new Date(Date.UTC(2026, 10, 29) + i * 1000).toISOString() }
    );
    const { normalize, load } = buildEltModel(SUMMARY, partial).tables[0];
    expect([normalize?.durationMs, load?.durationMs]).toEqual([null, null]);
  });
});

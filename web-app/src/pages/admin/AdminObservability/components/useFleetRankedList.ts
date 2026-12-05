import { useState } from "react";
import { type FleetSummary, matchesQuery } from "../fleetSummary";

/** Rows the list shows before it folds the rest. */
export const LIST_TOP = 11;

/** The ranked list's rows for a search, and whether its two folds are open. */
export const useFleetRankedList = (summary: FleetSummary, query: string) => {
  const [expanded, setExpanded] = useState(false);
  const [showIdle, setShowIdle] = useState(false);

  const searching = query.trim() !== "";
  const matched = summary.ranked.filter((o) => matchesQuery(o.row, query));
  const folded = matched.slice(LIST_TOP);
  return {
    searching,
    matched,
    folded,
    idleMatched: summary.idle.filter((r) => matchesQuery(r, query)),
    listed: searching || expanded ? matched : matched.slice(0, LIST_TOP),
    foldedTotal: folded.reduce((s, o) => s + o.row.cost_to_serve_usd, 0),
    scaleMax: summary.ranked[0]?.row.cost_to_serve_usd ?? 0,
    expanded,
    showIdle,
    toggleExpanded: () => setExpanded((v) => !v),
    toggleIdle: () => setShowIdle((v) => !v)
  };
};

export type FleetRankedList = ReturnType<typeof useFleetRankedList>;

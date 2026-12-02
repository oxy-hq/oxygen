import { useSearchParams } from "react-router-dom";
import { DECISION_RUN_STATUSES, type DecisionRunStatus } from "@/types/decision";

export const PAGE_SIZE = 50;

/** The runs list's filters, kept in the URL so a link reopens the same view. */
export function useRunsFilter() {
  const [params, setParams] = useSearchParams();
  const raw = params.get("status");
  const status = DECISION_RUN_STATUSES.find((s) => s === raw);
  const decision = params.get("decision") ?? undefined;
  const page = Math.max(0, Number.parseInt(params.get("page") ?? "0", 10) || 0);

  const update = (next: { status?: DecisionRunStatus; decision?: string; page?: number }) => {
    const out = new URLSearchParams();
    if (next.status) out.set("status", next.status);
    if (next.decision) out.set("decision", next.decision);
    if (next.page) out.set("page", String(next.page));
    setParams(out, { replace: true });
  };

  return {
    status,
    decision,
    page,
    filter: { status, decision, limit: PAGE_SIZE, offset: page * PAGE_SIZE },
    setStatus: (s: DecisionRunStatus | undefined) => update({ status: s, decision }),
    setDecision: (d: string | undefined) => update({ status, decision: d }),
    setPage: (p: number) => update({ status, decision, page: p })
  };
}

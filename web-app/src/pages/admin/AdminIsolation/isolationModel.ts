import type { IsolationKind, IsolationRun, IsolationSummary } from "@/services/api/adminIsolation";
import type { AdminKpi } from "../components/AdminKpiStrip";
import type { AdminTone } from "../components/adminTone";
import { formatCount } from "../utils";

export const KIND_LABEL: Record<IsolationKind, string> = {
  isolation_agent: "Claude CLI",
  isolation_probe: "Probe"
};

/**
 * An acquire this slow means the pool had no warm sandbox and one was started cold.
 * A warm one answers in about 100 ms.
 */
export const SLOW_ACQUIRE_MS = 5_000;

/** "97 ms", "2.4 s", "1 min 5 s"; `null` (no report) stays `null`, drawn as a dash. */
export function formatMs(ms: number | null): string | null {
  if (ms === null || !Number.isFinite(ms)) return null;
  if (ms < 1_000) return `${Math.round(ms)} ms`;
  if (ms < 60_000) return `${(ms / 1_000).toFixed(1)} s`;
  const seconds = Math.round(ms / 1_000);
  return `${Math.floor(seconds / 60)} min ${seconds % 60} s`;
}

/** A run's status as a tone and a word. Colour only for what needs a person. */
export function runStatus(status: string): { tone: AdminTone; label: string } {
  switch (status) {
    case "done":
      return { tone: "ok", label: "Done" };
    case "failed":
    case "dead":
      return { tone: "danger", label: "Failed" };
    case "cancelled":
      return { tone: "muted", label: "Cancelled" };
    case "running":
    case "delegating":
    case "awaiting_input":
      return { tone: "info", label: "Running" };
    default:
      return { tone: "info", label: status ? status[0].toUpperCase() + status.slice(1) : "—" };
  }
}

/** How the sandboxed program ended: "exit 0", "killed (9)", "timed out", or null. */
export function exitLabel(run: Pick<IsolationRun, "exit_kind" | "exit_code">): string | null {
  switch (run.exit_kind) {
    case "exited":
      return run.exit_code === null ? "exited" : `exit ${run.exit_code}`;
    case "killed":
      return "killed";
    case "timed_out":
      return "timed out";
    default:
      return null;
  }
}

/** The numbers the page leads with, for the summary's window. */
export function summaryKpis(s: IsolationSummary): AdminKpi[] {
  const window = `last ${s.days} days`;
  const p95 = s.acquire_p95_ms;
  return [
    {
      id: "runs",
      label: "Runs",
      value: formatCount(s.runs),
      caption: s.in_flight > 0 ? `${formatCount(s.in_flight)} running · ${window}` : window,
      quiet: s.runs === 0
    },
    {
      id: "failed",
      label: "Failed",
      value: formatCount(s.failed),
      caption: s.runs > 0 ? `${Math.round((s.failed / s.runs) * 100)}% of runs` : window,
      tone: s.failed > 0 ? "danger" : undefined,
      quiet: s.failed === 0,
      info: "Runs that ended failed. A Claude CLI run that finds no sandbox retries for up to 10 minutes before it fails; a refused probe fails at once, with the refusal as its error."
    },
    {
      id: "acquire-p50",
      label: "Acquire p50",
      value: formatMs(s.acquire_p50_ms),
      caption: "time to a sandbox",
      info: "How long a run waited for its sandbox, over the runs that got one, failed runs included. A warm pool answers in about 100 ms."
    },
    {
      id: "acquire-p95",
      label: "Acquire p95",
      value: formatMs(p95),
      caption:
        p95 !== null && p95 >= SLOW_ACQUIRE_MS ? "cold starts: pool ran dry" : "time to a sandbox",
      tone: p95 !== null && p95 >= SLOW_ACQUIRE_MS ? "warn" : undefined
    },
    {
      id: "model-calls",
      label: "Model calls",
      value: formatCount(s.model_calls),
      caption:
        s.failed_model_calls > 0
          ? `${formatCount(s.failed_model_calls)} refused by the provider`
          : `${formatCount(s.output_tokens)} tokens out`,
      tone: s.failed_model_calls > 0 ? "warn" : undefined,
      quiet: s.model_calls === 0,
      info: "Calls the model proxy forwarded for these runs. Refused: the provider answered non-2xx (a bad key, a limit, an outage)."
    }
  ];
}

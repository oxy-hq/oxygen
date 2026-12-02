/** Query keys of the simulation, decision and experiment pages. */

export const simulationKeys = {
  all: ["simulation"] as const,
  list: (projectId: string, branch: string) =>
    [...simulationKeys.all, "list", projectId, branch] as const,
  runs: (projectId: string) => [...simulationKeys.all, "runs", projectId] as const,
  run: (projectId: string, runId: string) =>
    [...simulationKeys.all, "run", projectId, runId] as const
};

/** No branch slot: the decision-run routes are never sent one (see `DecisionService`). */
export const decisionKeys = {
  all: ["decision"] as const,
  runs: (projectId: string, filter: object) => ["decision", "runs", projectId, filter] as const,
  run: (projectId: string, runId: string) => ["decision", "run", projectId, runId] as const,
  detail: (projectId: string, runId: string, candidate: number) =>
    ["decision", "detail", projectId, runId, candidate] as const,
  search: (projectId: string, runId: string) => ["decision", "search", projectId, runId] as const
};

/**
 * No branch slot on purpose: the `/experiments*` routes are never sent one
 * (see `ExperimentService`), so a per-branch cache would only ever hold copies
 * of the same answer.
 */
export const experimentKeys = {
  all: ["experiment"] as const,
  list: (projectId: string) => [...experimentKeys.all, "list", projectId] as const,
  proposals: (projectId: string, name: string) =>
    [...experimentKeys.all, "proposals", projectId, name] as const,
  run: (projectId: string, name: string) =>
    [...experimentKeys.all, "run", projectId, name] as const,
  result: (projectId: string, name: string) =>
    [...experimentKeys.all, "result", projectId, name] as const,
  interim: (projectId: string, name: string) =>
    [...experimentKeys.all, "interim", projectId, name] as const,
  design: (projectId: string, name: string) =>
    [...experimentKeys.all, "design", projectId, name] as const
};

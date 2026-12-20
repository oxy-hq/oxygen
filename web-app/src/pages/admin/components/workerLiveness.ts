import type { WorkerDto } from "@/services/api/internalJobs";
import type { AdminTone } from "./adminTone";

/**
 * How long a worker may go without claiming before it stops counting as alive.
 *
 * These thresholds decide whether the console says the fleet is fine, so they cannot sit
 * in one page's private helper while another page re-decides the same question with its
 * own numbers — the home and the Internal jobs page would then disagree about whether
 * anything is wrong.
 */
const ACTIVE_WITHIN_SECS = 60;
const IDLE_WITHIN_SECS = 300;

/**
 * A stale worker with nothing in flight, in a fleet that is still claiming, after this
 * long is taken to be gone rather than stuck (see `fleetLiveness`). Long, because it is
 * the fallback: an earlier rollout's pod is caught at once by its ReplicaSet, and this
 * only has to catch a pod its own ReplicaSet replaced. An hour's silence is still stale.
 */
export const RETIRED_AFTER_SECS = 6 * 3600;

export type WorkerLiveness = "active" | "idle" | "stale" | "retired";

/** Classify a worker by the age of its last claim. `null` has never claimed: stale. */
export function workerLiveness(lastClaimAt: string | null, now = Date.now()): WorkerLiveness {
  if (!lastClaimAt) return "stale";
  const ageSecs = (now - new Date(lastClaimAt).getTime()) / 1_000;
  if (ageSecs < ACTIVE_WITHIN_SECS) return "active";
  if (ageSecs < IDLE_WITHIN_SECS) return "idle";
  return "stale";
}

/**
 * Which rollout a worker belongs to: the Deployment's ReplicaSet, read from the pod name
 * in its id. `local·oxy-worker-6c87bd6bd7-nxhhg·8ee7b1e3` is pod `oxy-worker-6c87bd6bd7-nxhhg`
 * of ReplicaSet `oxy-worker-6c87bd6bd7`. `null` for an id that is not a Deployment pod's
 * (a laptop, a bare process), which then falls back to the claim-age rule.
 */
export function workerGeneration(workerId: string): string | null {
  return podOf(workerId)?.generation ?? null;
}

/**
 * The Deployment and the ReplicaSet a worker's pod belongs to:
 * `oxy-worker-6c87bd6bd7-nxhhg` is generation `oxy-worker-6c87bd6bd7` of Deployment
 * `oxy-worker`. Generations are compared only within one Deployment: serve pods claim
 * queue rows too, so a fleet can list two Deployments, and one's rollout says nothing
 * about the other's pods.
 */
function podOf(workerId: string): { deployment: string; generation: string } | null {
  const pod = workerId.split("·")[1];
  if (!pod) return null;
  // `<deployment>-<pod-template-hash>-<5-char suffix>`; the hash is 6–10 alphanumerics.
  const m = /^(.+)-([a-z0-9]{6,10})-[a-z0-9]{5}$/.exec(pod);
  return m ? { deployment: m[1], generation: `${m[1]}-${m[2]}` } : null;
}

/**
 * Liveness across a fleet, which can say one thing a single row cannot: **retired**.
 *
 * The worker table keeps a row per process that ever claimed, so every rollout leaves
 * its pods behind as "stale" forever. On prod the home read "9 workers stale of 12"
 * when all nine were pods of earlier ReplicaSets and the current three were claiming
 * fine. A stale worker with nothing in flight is retired, not down, when, **within its
 * own Deployment**, either
 *
 * - a newer generation (ReplicaSet) is live and claiming, or
 * - another pod is live and this one has not claimed for six hours (a pod its
 *   ReplicaSet replaced; an id with no ReplicaSet in it is its own group).
 *
 * Per Deployment, because serve pods claim too: a worker Deployment that stalls while
 * serve pods keep claiming must still read stale, not retired. A worker holding work is
 * never retired, and a Deployment with no live pod retires nothing by silence.
 */
export function fleetLiveness(workers: WorkerDto[], now = Date.now()): Map<string, WorkerLiveness> {
  const inferred = inferredLiveness(workers, now);
  return new Map(
    workers.map((w) => [
      w.worker_id,
      registryLiveness(w, now) ?? inferred.get(w.worker_id) ?? "stale"
    ])
  );
}

/**
 * What the worker registry says, when it says anything. A worker that heartbeats is alive
 * whether or not it claimed lately (a quiet queue leaves it idle, not stale); one that
 * stopped heartbeating without a clean shutdown is down; one that shut down cleanly is
 * retired. `unregistered` and an absent `state` (a worker that predates the registry) say
 * nothing: the claim-age inference below is only their fallback.
 */
function registryLiveness(w: WorkerDto, now: number): WorkerLiveness | null {
  switch (w.state) {
    case "live":
      return workerLiveness(w.last_claim_at, now) === "active" ? "active" : "idle";
    case "lost":
      return "stale";
    case "stopped":
      return "retired";
    default:
      return null;
  }
}

function inferredLiveness(workers: WorkerDto[], now: number): Map<string, WorkerLiveness> {
  const base = new Map(workers.map((w) => [w.worker_id, workerLiveness(w.last_claim_at, now)]));
  const live = workers.filter((w) => base.get(w.worker_id) !== "stale");
  const liveGeneration = newestLiveGeneration(live);
  const liveDeployments = new Set(live.map((w) => podOf(w.worker_id)?.deployment ?? ""));
  return new Map(
    workers.map((w) => {
      const l = base.get(w.worker_id) ?? "stale";
      if (l !== "stale" || w.inflight_count > 0) return [w.worker_id, l];
      const pod = podOf(w.worker_id);
      const deployment = pod?.deployment ?? "";
      const superseded =
        pod !== null &&
        liveGeneration.has(deployment) &&
        liveGeneration.get(deployment) !== pod.generation;
      const replaced = liveDeployments.has(deployment) && silentSecs(w, now) >= RETIRED_AFTER_SECS;
      return [w.worker_id, superseded || replaced ? "retired" : "stale"];
    })
  );
}

/** Per Deployment, the live generation holding the most recent claim. */
function newestLiveGeneration(live: WorkerDto[]): Map<string, string> {
  const newest = new Map<string, { generation: string; at: number }>();
  for (const w of live) {
    const pod = podOf(w.worker_id);
    if (!pod || !w.last_claim_at) continue;
    const at = new Date(w.last_claim_at).getTime();
    const seen = newest.get(pod.deployment);
    if (!seen || at > seen.at) newest.set(pod.deployment, { generation: pod.generation, at });
  }
  return new Map([...newest].map(([d, v]) => [d, v.generation]));
}

function silentSecs(w: WorkerDto, now: number): number {
  return w.last_claim_at
    ? (now - new Date(w.last_claim_at).getTime()) / 1_000
    : Number.POSITIVE_INFINITY;
}

export const WORKER_LIVENESS_LABEL: Record<WorkerLiveness, string> = {
  active: "Active",
  idle: "Idle",
  stale: "Stale",
  retired: "Retired"
};

/**
 * An idle worker is `warn`, not `danger`: a quiet queue produces idle workers and
 * nothing is wrong. Only a stale one has stopped answering.
 */
export const WORKER_LIVENESS_TONE: Record<WorkerLiveness, AdminTone> = {
  active: "ok",
  idle: "warn",
  stale: "danger",
  // An earlier rollout's pod: history, not a problem, so no colour.
  retired: "muted"
};

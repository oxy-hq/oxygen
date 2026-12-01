import { useIsFetching } from "@tanstack/react-query";
import { useMemo, useRef } from "react";
import queryKeys from "../queryKey";
import {
  type AppLifecycle,
  deriveLifecycle,
  type LifecycleAppRef,
  publishFactsDisagree
} from "./deriveLifecycle";
import { useAppBuilds } from "./useAppBuilds";
import { isNotFound, useListedAvailability, useStagingHeld } from "./useCustomApps";
import { useAppHealthIndex } from "./useFleetHealth";

export type { AppLifecycle, LifecycleAppRef } from "./deriveLifecycle";

/**
 * What is live, is it OK, and what could be promoted or rolled back — for one app,
 * answered once.
 *
 * Composes the queries every panel already runs — build history, fleet health,
 * staging/held — under their existing keys (`queryKeys.customApps.*`), so mounting this
 * beside `BuildHistory` or the fleet costs no extra request: each is a second observer on
 * the same cache entry. That is the point of composing rather than adding a fifth
 * endpoint; the backend's lifecycle is being unified separately and its wire shapes do
 * not change here.
 *
 * Availability comes from the registry row (`app.availability`, which the list carries),
 * kept live by re-reading the app's one registry row every minute
 * (`useListedAvailability`). A row without one has no availability to show.
 *
 * Takes the app rather than an id because the slug-addressed read (availability) and
 * `published_at` live on the row every caller already has; resolving an id to a row
 * here would be the one extra GET this hook exists to avoid.
 */
export function useAppLifecycle(app: LifecycleAppRef): AppLifecycle {
  const builds = useAppBuilds(app.id);
  const { rows: health } = useAppHealthIndex();
  const availability = useListedAvailability(app).reading ?? null;
  // One read, no polling: the card states the count; the staging banner is what watches it.
  const held = useStagingHeld(app.id, true, { poll: false });

  const healthRow = health?.get(app.id)?.health ?? null;
  const heldUnavailable = held.isError || isNotFound(held.error);

  const current = useMemo(
    () =>
      deriveLifecycle({
        app,
        history: builds.data,
        health: healthRow,
        availability,
        held: held.data ?? null,
        heldUnavailable,
        isLoading: builds.isLoading,
        error: builds.error
      }),
    [
      app,
      builds.data,
      builds.isLoading,
      builds.error,
      healthRow,
      availability,
      held.data,
      heldUnavailable
    ]
  );
  // Every read the card takes is under the `customApps` prefix, the app's row included,
  // and a publish or unpublish invalidates that whole prefix.
  const rereading = useIsFetching({ queryKey: queryKeys.customApps.all() }) > 0;
  return useSettledLifecycle(app.id, current, rereading);
}

/**
 * The lifecycle to show while a publish or unpublish is half read.
 *
 * Both verbs invalidate the app's row and its build history together, and the two land
 * in either order. In between, `published` and the live build contradict each other
 * ({@link publishFactsDisagree}). While that holds and a read is still in flight, this
 * keeps returning the last lifecycle that had settled, so the card moves from the old
 * state to the new one in one step and never shows the contradiction. Once nothing is
 * in flight the derived lifecycle is returned as it is: a disagreement that outlives
 * the reads is real data, not a race.
 */
function useSettledLifecycle(
  appId: string,
  current: AppLifecycle,
  rereading: boolean
): AppLifecycle {
  const settled = useRef<{ appId: string; lifecycle: AppLifecycle } | null>(null);
  const held = settled.current;
  if (rereading && publishFactsDisagree(current) && held?.appId === appId) {
    return held.lifecycle;
  }
  settled.current = { appId, lifecycle: current };
  return current;
}

// Pure pieces of the test context's fakes, out of `context.ts`: a notification's
// arguments, a source report's, and the kiosk a `devices.create` enrolls.

import * as nodeCryptoImport from "node:crypto";
import type { OxyKioskDevice, OxySourceReport } from "../custom-app/function-context";
import { PIPELINE_NAME } from "./gates";
import {
  MAX_NOTIFY_THREAD_CHARS,
  REFUSALS,
  RESERVED_NOTIFY_KIND_PREFIX,
  SURFACES
} from "./host-contract";
import { hostError, refuse, render } from "./host-error";

/**
 * `thread` as `notifications/input.rs` parses it, after the kind: absent, or a
 * string that is not blank and at most 128 characters. Its refusals carry the
 * parser's label.
 */
function notifyThreadRefusal(thread: unknown): Error | null {
  if (thread === undefined || thread === null) return null;
  const why =
    typeof thread !== "string"
      ? render(REFUSALS.notifyFieldType, { name: "thread" })
      : !thread.trim() || Array.from(thread).length > MAX_NOTIFY_THREAD_CHARS
        ? render(REFUSALS.notifyThreadLength, {})
        : null;
  return why === null ? null : refuse(SURFACES.notify, REFUSALS.notifyInvalidPayload, { why });
}

/** A notification's kind and thread, refused in the host's order. */
export function checkNotifyInput(
  a: Record<string, unknown>,
  declared: Record<string, unknown>
): void {
  const kind = String(a.kind);
  // Parsing the payload refuses the platform's namespace before the
  // declared kinds are read, so it wins even over a manifest declaring it.
  if (kind.startsWith(RESERVED_NOTIFY_KIND_PREFIX)) {
    throw refuse(SURFACES.notify, REFUSALS.notifyKindReserved, {
      kind,
      prefix: RESERVED_NOTIFY_KIND_PREFIX
    });
  }
  const badThread = notifyThreadRefusal(a.thread);
  if (badThread) throw badThread;
  // `Object.keys`, not `in` (which also finds "constructor") and not
  // `Object.hasOwn`, which this package's ES2020 lib does not declare.
  if (!Object.keys(declared).includes(kind)) {
    throw refuse(SURFACES.notify, REFUSALS.notifyKindUndeclared, { kind });
  }
}

/** A kiosk `devices.create` enrolls: unbound, at the place `a.locationId` names. */
export function newKiosk(
  name: string,
  a: Record<string, unknown>,
  places: readonly { id: string; name: string }[]
): OxyKioskDevice {
  const place = places.find((p) => p.id === a.locationId);
  const text = (v: unknown) => (typeof v === "string" ? v : null);
  return {
    id: nodeCryptoImport.randomUUID(),
    name,
    return_to: text(a.returnTo),
    created_at: new Date().toISOString(),
    bound_at: null,
    last_seen_at: null,
    revoked_at: null,
    enrol_expires_at: null,
    location_id: text(a.locationId),
    location_name: place?.name ?? null,
    idle_timeout_seconds: typeof a.idleTimeoutSeconds === "number" ? a.idleTimeoutSeconds : 28800
  };
}

/** A source report's arguments: each field present, and a pipeline's name. */
export function checkSourceReport(report: OxySourceReport): void {
  for (const key of ["file", "fileName", "pipeline", "workflowId"] as const) {
    if (typeof report[key] !== "string" || report[key].trim() === "") {
      throw hostError(
        SURFACES.oxygen,
        `AppActionInvalid: ctx.oxygen.sourceUploads.report needs \`${key}\``
      );
    }
  }
  if (!PIPELINE_NAME.test(report.pipeline)) {
    throw hostError(
      SURFACES.oxygen,
      "AppActionInvalid: `pipeline` must be a pipeline's name: 1–128 characters of [A-Za-z0-9_.-]"
    );
  }
}

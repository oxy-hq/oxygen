// `ctx.user.positions`: the org positions an Oxy Function's caller holds.
// Re-exported by `function-context.ts`, which stays within its recorded size
// (`.bca-baseline.toml`) with it in a file of its own.

/**
 * One entry of `ctx.user.positions`: a position the caller holds (Shift lead
 * at one store, Area Manager across the org), name-sorted, resolved on the
 * server by the same read that decides `ctx.user.reach`.
 *
 * - The list is empty when they hold none, and for a `"system"` invocation (a
 *   schedule, a webhook, an Airway step: nobody is rostered) and a `"device"`.
 *   A frontline worker's are their roster assignments.
 * - `ctx.user.positions` is optional because a server older than the field
 *   does not send it: read it with `holdsPosition(ctx.user, "Shift lead")`
 *   from `@oxy-hq/sdk/ops`, which answers `false` there rather than throwing.
 * - A fact, not a platform gate. Position names are the org's data and can be
 *   renamed in Settings, so the manifest never names one (`access` is
 *   `"admin"` or nothing); a check on a name lives in your code. It narrows
 *   what a caller may do in the app; it never widens what `appRole` refuses.
 */
export interface OxyPosition {
  /** `org_roles.id`: stable across a rename. */
  id: string;
  /** The org's name for it, as it stands now. */
  name: string;
  /** `"location"`: held at one place. `"franchisor"`: held across the org. */
  scope: "location" | "franchisor";
  /** Where it is held; `null` for an org-wide (`"franchisor"`) position. */
  locationId: string | null;
}

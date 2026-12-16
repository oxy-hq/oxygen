// `ctx.user.device`: the frontline device an Oxy Function's call came from.
// Re-exported by `function-context.ts`, which stays within its recorded size
// (`.bca-baseline.toml`) with it in a file of its own.

/**
 * `ctx.user.device` — the frontline device (a store till or tablet) that
 * called, present exactly when `ctx.user.kind === "device"`.
 *
 * A device calls a function only when the function declares `"devices": true`
 * in `oxy-app.json`, only in production, and only for an app an org admin
 * granted that device. It is not a person: `ctx.user.email`, `name`,
 * `appRole` and `orgRole` are absent, `teams` is empty and `reach` is the
 * device's own location. The run may not use `ctx.apps.*`, `ctx.events.*`,
 * `ctx.oxygen.*`, `ctx.platform.*` or `ctx.org.people()`.
 *
 * With `org.read` declared, `ctx.org.places()` and `ctx.org.assignments()`
 * answer the device's own location only, in the same shapes as for a person:
 * its place and that place's ancestors, and the assignments at it plus the
 * org-wide ones of the people who also hold one there. A device with no
 * location is refused them (`OrgCapabilityMissing`), never given the whole
 * org.
 */
export interface OxyFunctionDevice {
  /** The device's id — the same as `ctx.user.id`. Never a user id. */
  id: string;
  /** The location the device was placed at, or `null`. */
  locationId: string | null;
  /** The device's org — always the app's org. */
  orgId: string;
  /** The admin's label for the device ("Front till"). Free text. */
  name: string;
}

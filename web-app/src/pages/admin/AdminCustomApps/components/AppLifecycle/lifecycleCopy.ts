/**
 * The words every lifecycle action confirms with — one copy, read by the console, the
 * dossier, the settings panel and both partner panels.
 *
 * Before this, "publish" was a Switch with no confirmation on the partner console, a
 * "Re-publish" button in Settings, and "Make live" in the build history; the same
 * pointer move read three different ways depending on which panel you were on. A
 * confirm names what customers will see next and that it can be undone here, in one
 * plain sentence, and nothing else.
 */
/** How many apps the batch promote's confirm names before it counts the rest. */
const PROMOTE_NAMED = 5;

export interface ConfirmCopy {
  title: string;
  description: string;
  confirm: string;
}

/** An id that starts as a commit does (12 or more hex digits): the random id `oxyc`
 *  makes, and a CI id, `<sha>-<run>.<attempt>`. */
const COMMIT_LIKE = /^[0-9a-f]{12}/i;

/**
 * A build id as the console shows it: a commit-style id cut to its first 7 digits,
 * the way git shows a commit, and any other id as it was written. An id a person
 * chose (`storefront-1.2.0`, `pulse-r5-02df9f7c9926`) was cut to `storefr` and
 * `pulse-r`, which named no build.
 */
export const shortBuildId = (s: string) => (COMMIT_LIKE.test(s) ? s.slice(0, 7) : s);

export const LIFECYCLE_COPY = {
  /** Point production at the build staging is serving. */
  promote: (draft: string, live: string | null): ConfirmCopy => ({
    title: "Promote staging to production?",
    description: `Customers will see build ${shortBuildId(draft)}${
      live ? ` instead of ${shortBuildId(live)}` : ""
    } immediately. You can roll back here at any time.`,
    confirm: "Promote to production"
  }),

  /** First publish: the app appears for the org's members. `null` when the surface
   *  does not know the org's slug (a partner's per-org panel). */
  publish: (orgSlug: string | null): ConfirmCopy => ({
    title: "Publish this app?",
    description: `Members of ${orgSlug ?? "this organization"} can open it immediately. You can unpublish here at any time.`,
    confirm: "Publish"
  }),

  /** Move the live pointer to a retained build. */
  rollback: (target: string, live: string | null): ConfirmCopy => ({
    title: "Roll back to this build?",
    description: `Customers will see build ${shortBuildId(target)}${
      live ? ` instead of ${shortBuildId(live)}` : ""
    } immediately. You can switch again here at any time.`,
    confirm: "Roll back"
  }),

  unpublish: (): ConfirmCopy => ({
    title: "Unpublish this app?",
    description:
      "Customers lose access immediately. The builds stay; you can publish again here at any time.",
    confirm: "Unpublish"
  }),

  /**
   * The fleet's batch action: every selected app's newest build goes live. The confirm
   * names the apps it touches, so "Promote latest 86" is never the only thing an
   * operator read before 86 production pointers moved.
   */
  promoteLatest: (apps: readonly { org_slug: string; slug: string }[]): ConfirmCopy => {
    const count = apps.length;
    const named = apps.slice(0, PROMOTE_NAMED).map((a) => `${a.org_slug}/${a.slug}`);
    const rest = count - named.length;
    return {
      title: `Promote the latest build on ${count} app${count === 1 ? "" : "s"}?`,
      description: `Each app's newest build goes live in production now: ${named.join(", ")}${rest > 0 ? `, and ${rest} more` : ""}. Apps already serving their newest build are unchanged. You can roll any of them back from its console.`,
      confirm: `Promote ${count} app${count === 1 ? "" : "s"}`
    };
  }
} as const;

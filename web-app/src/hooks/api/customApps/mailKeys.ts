/**
 * The query keys of an app's inbound mail. Their own module because `../queryKey.ts`
 * is past the size the code-metrics gate allows; the values sit under the
 * `customApps` prefix, so `queryKeys.customApps.all()` still invalidates them.
 */
export const mailKeys = {
  /** Everything about one app's mail, in every environment. */
  app: (id: string) => ["customApps", "mail", id] as const,
  info: (id: string, environment: string) =>
    ["customApps", "mail", id, "info", environment] as const,
  held: (id: string, environment: string) =>
    ["customApps", "mail", id, "held", environment] as const
};

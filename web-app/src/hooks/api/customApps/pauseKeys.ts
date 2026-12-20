/**
 * The query keys of the operator control plane. Their own module because
 * `../queryKey.ts` is past the size the code-metrics gate allows; the values sit under
 * the `customApps` prefix, so `queryKeys.customApps.all()` still invalidates them.
 */
export const pauseKeys = {
  /** One app's pause state. */
  functionsAccess: (id: string) => ["customApps", "functionsAccess", id] as const,
  /** The fleet's failing functions, for one window and scope. */
  functionFailures: (query: object) => ["customApps", "functionFailures", query] as const,
  /** Every failing-functions read, whatever its window. */
  allFunctionFailures: () => ["customApps", "functionFailures"] as const
};

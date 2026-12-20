/**
 * Query keys of the access control plane. Under `appAdmins` so a grant write, which
 * invalidates that prefix, also refreshes what a person's access page and the catalog show.
 */
export const accessKeys = {
  catalog: ["appAdmins", "catalog"] as const,
  userAccess: (userId: string) => ["appAdmins", "user-access", userId] as const,
  assumeHistory: ["appAdmins", "assume-history"] as const
};

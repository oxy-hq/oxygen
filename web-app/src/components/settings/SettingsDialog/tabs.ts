/**
 * The tabs of the settings sections that have them, in the order they show. A tab is addressable
 * by a link as a third segment of the section id (`?settings=organization.api_tokens.personal`),
 * so these ids are part of a URL people hold: add to them, never rename one.
 */

/** Organization → API tokens. */
/** `policy` was a fifth tab, now drawn under All tokens; its links redirect there (`RENAMED_SECTIONS`). */
export const API_TOKENS_TABS = ["personal", "service_accounts", "apps", "all"] as const;
export type ApiTokensTab = (typeof API_TOKENS_TABS)[number];

/** Organization → Secrets. */
export const SECRETS_TABS = ["shared", "app"] as const;
export type SecretsTab = (typeof SECRETS_TABS)[number];

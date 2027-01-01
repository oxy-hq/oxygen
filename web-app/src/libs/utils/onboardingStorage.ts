/**
 * Per-workspace localStorage for the agentic onboarding wizard. Lives at the
 * utility layer so foundational consumers (AuthContext, Home) don't need to
 * reach into the wizard's internals to read/clear it.
 *
 * Keys are `oxy_onboarding_state:{storage_key}`, where `storage_key` comes
 * from the server (`WorkspaceDetailsResponse`): workspace UUID in cloud,
 * `local:{path-hash}` in local — see `compute_workspace_storage_key` in
 * the Rust side for the path-derivation contract.
 */

const STORAGE_KEY_PREFIX = "oxy_onboarding_state:";
/**
 * Marks that the user chose to leave setup incomplete for a workspace (e.g.
 * clicked "Skip for now"). Separate from the wizard-state key so dismissing
 * the redirect doesn't disturb any in-progress step the user may resume.
 */
const DISMISS_KEY_PREFIX = "oxy_onboarding_dismissed:";
const LEGACY_GLOBAL_KEY = "oxy_onboarding_state";
/** Pre-`storage_key` local-mode entries were keyed under the nil UUID. */
const LEGACY_LOCAL_NIL_UUID_KEY = `${STORAGE_KEY_PREFIX}00000000-0000-0000-0000-000000000000`;

export function clearAllOnboardingState(): void {
  try {
    localStorage.removeItem(LEGACY_GLOBAL_KEY);
    const toRemove: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (k?.startsWith(STORAGE_KEY_PREFIX) || k?.startsWith(DISMISS_KEY_PREFIX)) toRemove.push(k);
    }
    for (const k of toRemove) localStorage.removeItem(k);
  } catch {
    // ignore
  }
}

/** One-shot cleanup for upgraders carrying a pre-`storage_key` entry. */
export function clearLegacyLocalOnboardingState(): void {
  try {
    localStorage.removeItem(LEGACY_LOCAL_NIL_UUID_KEY);
  } catch {
    // ignore
  }
}

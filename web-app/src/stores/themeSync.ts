// One light/dark mode per person, shared by Oxygen and every custom app.
//
// This browser's copy (`theme-storage`, the `useTheme` store) paints the first
// frame, so nothing flashes; then the server's copy (`GET /api/me/appearance`)
// applies, and it is read again whenever the tab is shown, so a change made in
// an app (or another tab, or another device) shows up here. A change made here
// writes both. The first time the server has no mode for the person but this
// browser has one, the browser's is written up, once per browser, so nobody's
// earlier choice is lost.
//
// A crew sign-in, local mode and a server older than the route all answer 404
// (or nothing): the browser's copy is then the only one, as before.
//
// Custom apps served by path from this host (`/customer-apps/<org>/<app>/`)
// keep their own copy on this origin, `localStorage["oxy-person-mode"]`, which
// their pre-paint shows before their shell reads the server. Oxygen tells that
// copy what it was told: the server's mode on every read, a choice made here
// while the server answers. Only those: a value read from a browser copy is
// never passed on, since a write in answer to one is how the apps' tabs once
// echoed two modes at each other (SDK 2.35.1, 2 Dec). Without this, changing
// the mode here left the apps' copy stale, and every app opened next painted
// the old mode first.

import { AppearanceService } from "@/services/api/appearance";
import useTheme, {
  DEFAULT_THEME_MODE,
  isThemeMode,
  THEME_STORAGE_KEY,
  type ThemeMode
} from "./useTheme";

/** Set once this browser's copy has been written up to a server that had none. */
export const THEME_UPLOADED_KEY = "theme-storage-uploaded";

/** The apps' copy of the person's mode on this origin: the SDK's `OXY_PERSON_MODE_KEY`. */
export const APPS_MODE_KEY = "oxy-person-mode";

type ReadableStorage = Pick<Storage, "getItem">;

/** The mode this browser's own copy holds, or null when it holds none. */
export function localChoice(storage: ReadableStorage | null): ThemeMode | null {
  try {
    const raw = storage?.getItem(THEME_STORAGE_KEY);
    if (!raw) return null;
    const mode = (JSON.parse(raw) as { state?: { mode?: unknown } } | null)?.state?.mode;
    return isThemeMode(mode) ? mode : null;
  } catch {
    return null;
  }
}

/** What one read of the server's copy leads to. */
export type SyncStep =
  | { kind: "adopt"; mode: ThemeMode }
  | { kind: "upload"; mode: ThemeMode }
  | { kind: "none" };

/**
 * Pure: the server's mode wins when it has one. When it has none, this
 * browser's own choice goes up, unless this browser already wrote one up (then
 * this is another account on a shared browser); otherwise the person has not
 * chosen and Oxygen's default applies, as it does in every app.
 */
export function decide(
  server: ThemeMode | null,
  local: ThemeMode | null,
  current: ThemeMode,
  uploadedBefore: boolean
): SyncStep {
  if (server) return server === current ? { kind: "none" } : { kind: "adopt", mode: server };
  if (local && !uploadedBefore) return { kind: "upload", mode: local };
  return current === DEFAULT_THEME_MODE
    ? { kind: "none" }
    : { kind: "adopt", mode: DEFAULT_THEME_MODE };
}

let live = false;
let edits = 0;
let pendingLocal = false;

function storage(): Storage | null {
  try {
    return typeof window === "undefined" ? null : window.localStorage;
  } catch {
    return null;
  }
}

function uploadedBefore(): boolean {
  try {
    return !!storage()?.getItem(THEME_UPLOADED_KEY);
  } catch {
    return false;
  }
}

function markUploaded() {
  try {
    storage()?.setItem(THEME_UPLOADED_KEY, "1");
  } catch {
    // Blocked storage: the next load may write it up again, which is harmless.
  }
}

/** Tell the apps on this origin a mode Oxygen was told (see the header). Never throws. */
function tellApps(mode: ThemeMode): void {
  try {
    if (isThemeMode(mode)) storage()?.setItem(APPS_MODE_KEY, mode);
  } catch {
    // Blocked storage: each app still reads the server's mode once its shell loads.
  }
}

/** Write the mode up; true when the server kept it. Never throws. */
function save(mode: ThemeMode): Promise<boolean> {
  return AppearanceService.save(mode).then(
    () => true,
    (error: unknown) => {
      console.warn("Saving the light/dark mode failed", error);
      return false;
    }
  );
}

/**
 * Read the server's copy and apply it. Safe to call on every tab show: a read
 * that fails leaves the browser's copy in charge, and a choice made while the
 * read was in flight is written up rather than overwritten.
 */
export async function pullThemeMode(): Promise<void> {
  const before = edits;
  let server: ThemeMode | null;
  try {
    server = (await AppearanceService.get()).mode;
  } catch {
    return;
  }
  live = true;
  const current = useTheme.getState().mode;
  // A choice made while a write up is in flight has told the apps already; the older write's
  // answer must not tell them the mode it replaced.
  if (pendingLocal || edits !== before) {
    pendingLocal = false;
    const sent = edits;
    if ((await save(current)) && edits === sent) tellApps(current);
    return;
  }
  const step = decide(server, localChoice(storage()), current, uploadedBefore());
  if (step.kind === "adopt") useTheme.getState().setMode(step.mode);
  if (step.kind === "upload") {
    const sent = edits;
    if (await save(step.mode)) {
      markUploaded();
      if (edits === sent) tellApps(step.mode);
    }
    return;
  }
  // The server's mode, or Oxygen's default for a person who has not chosen (as the apps read it).
  tellApps(server ?? DEFAULT_THEME_MODE);
}

/** The person picked a mode (the theme toggle, Settings → Appearance). */
export function chooseThemeMode(mode: ThemeMode): void {
  edits += 1;
  useTheme.getState().setMode(mode);
  if (live) {
    void save(mode);
    tellApps(mode);
  } else pendingLocal = true;
}

/** Test seam: forget what this module learned. */
export function resetThemeSyncForTests(): void {
  live = false;
  edits = 0;
  pendingLocal = false;
}

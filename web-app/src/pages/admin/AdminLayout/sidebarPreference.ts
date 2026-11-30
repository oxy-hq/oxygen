import { useCallback, useEffect, useState } from "react";

/**
 * Where this browser remembers the admin rail open.
 *
 * The same key shape and the same `"true"` / `"false"` format the product rail uses
 * (`components/Shell/ToggleRail`'s `RAIL_EXPANDED_KEY`), under a name only the admin
 * console reads.
 */
const KEY = "oxy.admin.rail.expanded";

/**
 * The admin rail's open state, remembered per browser — and **not** shared with every
 * other sidebar in the app.
 *
 * The console's rail is the product rail (`ToggleRail`) since it took the home's design,
 * but its state stays here, under its own key and with its own default: an operator
 * opening the console meets the names, while the product rail starts closed. Sharing
 * one flag would carry a collapse on one surface to the other, which is the leak the
 * shared shadcn `sidebar_state` cookie once caused (a ⌘B on `/local/home` opened
 * `/admin/apps` as a strip of marks nobody had collapsed).
 *
 * Storage access is guarded on both sides: private-mode Safari throws on the accessor
 * itself, and the read runs in a `useState` initialiser. Unset or unreadable means open,
 * so nobody meets a rail of unlabelled marks they never asked for.
 */
export function useAdminRailOpen(): [open: boolean, setOpen: (open: boolean) => void] {
  return useConsoleRailOpen(KEY);
}

export const ADMIN_RAIL_EXPANDED_KEY = KEY;

/** The partner console's rail, the same rail under its own key (`PartnerLayout`). */
export const PARTNER_RAIL_EXPANDED_KEY = "oxy.partner.rail.expanded";

/** A console rail's open state under `key`: unset or unreadable is open. */
export function useConsoleRailOpen(key: string): [open: boolean, setOpen: (open: boolean) => void] {
  const [open, setOpenState] = useState(() => {
    try {
      return localStorage.getItem(key) !== "false";
    } catch {
      return true;
    }
  });

  const setOpen = useCallback(
    (next: boolean) => {
      setOpenState(next);
      try {
        localStorage.setItem(key, String(next));
      } catch {
        // Private mode or full storage: the choice lasts for this page only.
      }
    },
    [key]
  );

  return [open, setOpen];
}

/**
 * ⌘B / Ctrl+B opens and closes the rail, as it did while the console drew shadcn's
 * sidebar (whose provider bound it). Not while typing in a rich editor, where ⌘B is bold.
 */
export function useRailShortcut(open: boolean, setOpen: (open: boolean) => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key.toLowerCase() !== "b" || !(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey) {
        return;
      }
      if (e.target instanceof HTMLElement && e.target.isContentEditable) return;
      e.preventDefault();
      setOpen(!open);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, setOpen]);
}

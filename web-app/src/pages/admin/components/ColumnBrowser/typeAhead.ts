/** How long a type-ahead buffer stands before the next keystroke starts a new one. */
export const TYPE_AHEAD_MS = 700;

/**
 * Where a type-ahead buffer lands: the first row at or after the cursor whose label
 * starts with it, wrapping once, or `null` when nothing does.
 *
 * A single character searches from *after* the cursor, so pressing `s` repeatedly cycles
 * through everything beginning with it — the listbox convention, and the one that makes
 * two apps called "Store ops" reachable. Two or more search from the cursor itself, so
 * typing `s`, `t`, `o` refines onto one row instead of skipping past it.
 */
export function typeAheadTarget(
  labels: readonly string[],
  buffer: string,
  cursor: number
): number | null {
  const needle = buffer.toLowerCase();
  if (!needle || labels.length === 0) return null;
  const from = cursor + (needle.length > 1 ? 0 : 1);
  for (let step = 0; step < labels.length; step += 1) {
    const index = (from + step + labels.length) % labels.length;
    if (labels[index].toLowerCase().startsWith(needle)) return index;
  }
  return null;
}

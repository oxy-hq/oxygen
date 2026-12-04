import { useCallback, useMemo } from "react";
import { useSearchParams } from "react-router-dom";

/**
 * A staff list's filters, kept in the URL (`?search=acme&status=failed`) so a filtered
 * view can be linked, reloaded and reached from a finding on the console home. An
 * empty value removes its parameter.
 */
export function useAdminListParams<K extends string>(
  keys: readonly K[]
): [Partial<Record<K, string>>, (key: K, value: string | undefined) => void] {
  const [searchParams, setSearchParams] = useSearchParams();
  const values = useMemo(() => {
    const out: Partial<Record<K, string>> = {};
    for (const key of keys) {
      const value = searchParams.get(key);
      if (value) out[key] = value;
    }
    return out;
  }, [keys, searchParams]);
  const set = useCallback(
    (key: K, value: string | undefined) =>
      setSearchParams(
        (previous) => {
          const next = new URLSearchParams(previous);
          if (value) next.set(key, value);
          else next.delete(key);
          return next;
        },
        { replace: true }
      ),
    [setSearchParams]
  );
  return [values, set];
}

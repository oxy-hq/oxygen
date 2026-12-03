import { useEffect, useState } from "react";

/** `value`, once it has stood still for `ms`: a filter box's text, before it becomes a request. */
export function useDebounced<T>(value: T, ms = 200): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setSettled(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return settled;
}

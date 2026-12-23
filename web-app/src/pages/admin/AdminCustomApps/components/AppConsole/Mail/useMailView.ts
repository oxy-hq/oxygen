import { useCallback } from "react";
import { useSearchParams } from "react-router-dom";
import type { MailStateFilter } from "@/types/appMail";

const STATE = "state";
const MESSAGE = "message";
const FILTERS: readonly string[] = ["held", "failed", "rejected", "delivered"];

const filterFrom = (value: string | null): MailStateFilter | undefined =>
  value && FILTERS.includes(value) ? (value as MailStateFilter) : undefined;

/**
 * What the Mail page shows, as the address says it: `?state=held` narrows the list and
 * `?message=<id>` opens one, so either can be linked and Back undoes it. The search text
 * is not here on purpose: it is often an email address, and an address stays out of URLs.
 */
export const useMailView = () => {
  const [params, setParams] = useSearchParams();
  const set = useCallback(
    (key: string, value: string | undefined, replace = false) =>
      setParams(
        (previous) => {
          const next = new URLSearchParams(previous);
          if (value) next.set(key, value);
          else next.delete(key);
          return next;
        },
        { replace }
      ),
    [setParams]
  );
  return {
    state: filterFrom(params.get(STATE)),
    messageId: params.get(MESSAGE),
    setState: (state: MailStateFilter | undefined) => set(STATE, state),
    openMessage: (id: string) => set(MESSAGE, id),
    closeMessage: () => set(MESSAGE, undefined, true)
  };
};

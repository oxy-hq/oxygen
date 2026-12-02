import { useEffect, useRef, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { tokenIdParam } from "./auditCredential";
import { type AuditUrlState, readAuditUrl } from "./auditQuery";

export type AuditUrlKey = "system" | "since" | "until" | "page";

export interface AuditUrl {
  url: AuditUrlState;
  tokenId: string | undefined;
  setTokenId: (id: string | null) => void;
  /** Set or clear one key; any change but the page's own starts again at page 1. */
  setParam: (key: AuditUrlKey, value: string | null) => void;
  /** Drop the token, the dates and the page; `?system=` is a view, not a filter, and stays. */
  clearFilters: () => void;
}

/** What `/admin/audit` keeps in the URL, so a filtered, paged view is a link. */
export function useAuditUrl(): AuditUrl {
  const [searchParams, setSearchParams] = useSearchParams();
  const edit = (change: (next: URLSearchParams) => void, replace = true) =>
    setSearchParams(
      (current) => {
        const next = new URLSearchParams(current);
        change(next);
        return next;
      },
      { replace }
    );
  return {
    url: readAuditUrl(searchParams),
    tokenId: tokenIdParam(searchParams.get("token_id")),
    // A token is a filter like any other: narrowing to one (or widening again) starts at
    // the newest page, or page 4 of the whole log becomes page 4 of one token's trail.
    setTokenId: (id) =>
      edit((next) => {
        if (id) next.set("token_id", id);
        else next.delete("token_id");
        next.delete("page");
      }),
    setParam: (key, value) =>
      edit((next) => {
        if (value) next.set(key, value);
        else next.delete(key);
        if (key !== "page") next.delete("page");
      }, key !== "page"),
    clearFilters: () =>
      edit((next) => {
        for (const key of ["token_id", "since", "until", "page"]) next.delete(key);
      })
  };
}

/** Debounce a fast-changing string (e.g. a search box) by `ms`. */
function useDebounced(value: string, ms = 300): string {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setDebounced(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return debounced;
}

/**
 * The typed filters (search, action, outcome), debounced. When they move, the page they
 * were read under means something else: `onChange` is told, once per change, not on mount.
 */
export function useAuditTextFilters(onChange: () => void) {
  const [qInput, setQInput] = useState("");
  const [actionInput, setActionInput] = useState("");
  const [outcome, setOutcome] = useState("all");
  const q = useDebounced(qInput);
  const action = useDebounced(actionInput);

  const typed = `${q}\u0000${action}\u0000${outcome}`;
  const lastTyped = useRef(typed);
  // biome-ignore lint/correctness/useExhaustiveDependencies: fire only when the typed filters move
  useEffect(() => {
    if (lastTyped.current === typed) return;
    lastTyped.current = typed;
    onChange();
  }, [typed]);

  return {
    inputs: { qInput, setQInput, actionInput, setActionInput, outcome, setOutcome },
    applied: { q, action, outcome: outcome === "all" ? undefined : outcome },
    any: !!q || !!action || outcome !== "all",
    clear: () => {
      setQInput("");
      setActionInput("");
      setOutcome("all");
    }
  };
}

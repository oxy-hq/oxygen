import { useSearchParams } from "react-router-dom";
import { parseKind, type TokenKindId } from "./tokenRows";

export type TokensUrlKey = "kind" | "q" | "page";

/**
 * What `/admin/tokens` keeps in the URL: the kind chip, the search and the page. Every control
 * writes it, so a filtered page is a link; a new filter starts at page 1.
 */
export function useTokensUrl(reachable: TokenKindId[]) {
  const [params, setParams] = useSearchParams();
  const setParam = (key: TokensUrlKey, value: string | null) => {
    const update = new URLSearchParams(params);
    if (value) update.set(key, value);
    else update.delete(key);
    if (key !== "page") update.delete("page");
    setParams(update, { replace: true });
  };
  return {
    kind: parseKind(params.get("kind"), reachable),
    query: params.get("q") ?? "",
    page: Number(params.get("page") ?? "1"),
    setParam,
    setKind: (next: TokenKindId | "all") => setParam("kind", next === "all" ? null : next)
  };
}

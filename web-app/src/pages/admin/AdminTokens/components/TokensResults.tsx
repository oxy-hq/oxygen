import TablePagination from "@/components/ui/TablePagination";
import type { Token } from "@/types/apiToken";
import { type EntryPage, TOKENS_PAGE_SIZE } from "../tokenGroups";
import { kindInfo, type TokenKindId, type TokenRow } from "../tokenRows";
import { TokensTable } from "./TokensTable";
import { AREA } from "./tokensArea";

/** What the list says when nothing is left to show, and why. */
function noneMessage(query: string, kind: TokenKindId | "all"): string {
  const q = query.trim();
  if (q) return `No token matches “${q}”.`;
  return kind === "all" ? "No tokens to show." : `No ${kindInfo(kind).label.toLowerCase()} tokens.`;
}

/** One page of lines and the pager under it, or the sentence that says why there are none. */
export function TokensResults({
  matched,
  paged,
  query,
  kind,
  onPage,
  table
}: {
  /** The rows the kind, filters and search left, before grouping. */
  matched: number;
  paged: EntryPage;
  query: string;
  kind: TokenKindId | "all";
  onPage: (page: number) => void;
  table: {
    fetched: number;
    limit: number;
    revokingKey: string | null;
    onRevoke: (row: TokenRow) => void;
    trailHref?: (token: Token) => string;
  };
}) {
  if (matched === 0) {
    return (
      <p
        className=' border border-border/60 border-dashed px-4 py-6 text-center text-muted-foreground text-xs'
        data-testid={`${AREA}-none`}
      >
        {noneMessage(query, kind)}
      </p>
    );
  }
  return (
    <>
      <TokensTable entries={paged.entries} {...table} />
      <TablePagination
        currentPage={paged.page}
        totalPages={paged.pages}
        totalItems={paged.total}
        pageSize={TOKENS_PAGE_SIZE}
        onPageChange={onPage}
        itemLabel={matched === paged.total ? "tokens" : "lines"}
      />
    </>
  );
}

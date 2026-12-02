import { Input } from "@/components/ui/shadcn/input";
import { cn } from "@/libs/shadcn/utils";
import { formatCount } from "@/pages/admin/utils";
import type { TokenKindId, TokenKindInfo } from "../tokenRows";
import { AREA } from "./tokensArea";

/** The search box and the kind chips above the list. A chip appears only when two kinds can. */
export function TokensToolbar({
  query,
  onQuery,
  kind,
  onKind,
  kinds,
  total,
  counts
}: {
  query: string;
  onQuery: (q: string | null) => void;
  kind: TokenKindId | "all";
  onKind: (kind: TokenKindId | "all") => void;
  kinds: TokenKindInfo[];
  total: number;
  counts: Record<TokenKindId, number>;
}) {
  return (
    <div className='flex flex-wrap items-center gap-2'>
      <Input
        type='search'
        placeholder='Search name, owner, app or prefix…'
        aria-label='Search tokens'
        value={query}
        onChange={(e) => onQuery(e.target.value || null)}
        className='h-7 max-w-xs text-xs'
        data-testid={`${AREA}-search`}
      />
      {kinds.length > 1 ? (
        <fieldset
          className='m-0 flex min-w-0 flex-wrap items-center gap-1 border-0 p-0'
          data-testid={`${AREA}-kinds`}
        >
          <legend className='sr-only'>Kind</legend>
          <KindChip
            label='All'
            count={total}
            on={kind === "all"}
            onClick={() => onKind("all")}
            testId='all'
          />
          {kinds.map((k) => (
            <KindChip
              key={k.id}
              label={k.label}
              count={counts[k.id]}
              on={kind === k.id}
              onClick={() => onKind(k.id)}
              testId={k.id}
            />
          ))}
        </fieldset>
      ) : null}
    </div>
  );
}

const KindChip = ({
  label,
  count,
  on,
  onClick,
  testId
}: {
  label: string;
  count: number;
  on: boolean;
  onClick: () => void;
  testId: string;
}) => (
  <button
    type='button'
    onClick={onClick}
    aria-pressed={on}
    data-testid={`${AREA}-kind-${testId}`}
    className={cn(
      "px-2 py-1 font-medium text-xs transition-colors",
      on
        ? "bg-foreground text-background"
        : "text-muted-foreground hover:bg-muted hover:text-foreground"
    )}
  >
    {label}{" "}
    <span className={cn("tabular-nums", !on && "text-subtle-foreground")}>
      {formatCount(count)}
    </span>
  </button>
);

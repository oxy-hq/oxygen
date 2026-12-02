import { CaretRightIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { TableCell, TableRow } from "@/components/ui/shadcn/table";
import { cn } from "@/libs/shadcn/utils";
import { TOKEN_CELL } from "@/pages/admin/components/TokenList/TokenCells";
import { relativeTime } from "@/pages/admin/utils";
import { TokenExpiry } from "@/services/api/tokenExpiry";
import { publishOwner, type TokenEntry } from "../tokenGroups";
import { kindInfo, type TokenRow } from "../tokenRows";
import { KindCell, PublishTokenRow, publishReach } from "./PublishTokenRow";
import { AREA } from "./tokensArea";

/** Members drawn per step when a group is open: a workflow can hold hundreds. */
const STEP = 25;

type Group = Extract<TokenEntry, { type: "group" }>;

/**
 * The tokens one machine identity minted, one per CI run, as one line: the workflow, how many,
 * how many still work, and when any of them was last used. Opening it lists the members
 * (`STEP` at a time), each revocable as on its own line.
 */
export function TokenGroupRow({
  group,
  revokingKey,
  onRevoke
}: {
  group: Group;
  revokingKey: string | null;
  onRevoke: (row: TokenRow) => void;
}) {
  const [shown, setShown] = useState(0);
  return (
    <>
      <TokenGroupLine
        group={group}
        open={shown > 0}
        onToggle={() => setShown(shown > 0 ? 0 : STEP)}
      />
      {group.rows
        .slice(0, shown)
        .map((row) =>
          row.kind === "publish" ? (
            <PublishTokenRow
              key={`${row.kind}:${row.id}`}
              token={row.token}
              nested
              revoking={revokingKey === `${row.kind}:${row.id}`}
              onRevoke={() => onRevoke(row)}
            />
          ) : null
        )}
      {shown > 0 && shown < group.rows.length ? (
        <GroupMore
          shown={shown}
          total={group.rows.length}
          onMore={() => setShown((n) => n + STEP)}
        />
      ) : null}
    </>
  );
}

/** The group's own line, in the table's columns. */
function TokenGroupLine({
  group,
  open,
  onToggle
}: {
  group: Group;
  open: boolean;
  onToggle: () => void;
}) {
  const first = group.rows[0];
  const publish = first.kind === "publish" ? first.token : null;
  return (
    <TableRow
      className='border-border/50'
      data-testid={`${AREA}-group`}
      data-group-key={group.key}
      data-group-size={group.rows.length}
    >
      <TableCell className={TOKEN_CELL} title={first.name}>
        <span className='flex min-w-0 items-center gap-1'>
          <Button
            variant='ghost'
            size='icon'
            className='size-5 shrink-0 text-muted-foreground'
            onClick={onToggle}
            aria-expanded={open}
            aria-label={`${open ? "Hide" : "Show"} the ${group.rows.length} tokens of ${group.name.lead}`}
            data-testid={`${AREA}-group-toggle`}
          >
            <CaretRightIcon className={cn("size-3 transition-transform", open && "rotate-90")} />
          </Button>
          <span className='max-w-3/4 shrink-0 truncate font-medium'>{group.name.lead}</span>
          {group.name.tail ? (
            <span className='min-w-0 shrink truncate text-muted-foreground'>{group.name.tail}</span>
          ) : null}
          <span className='shrink-0 font-medium tabular-nums' data-testid={`${AREA}-group-count`}>
            ×{group.rows.length}
          </span>
        </span>
      </TableCell>
      <KindCell label={kindInfo(first.kind).label} />
      <TableCell className={cn(TOKEN_CELL, "truncate")}>
        {publish ? publishOwner(publish) : group.name.issuer}
      </TableCell>
      <TableCell className={cn(TOKEN_CELL, "truncate")}>
        {publish ? publishReach(publish) : null}
      </TableCell>
      <GroupLiveCell live={group.live} />
      <TableCell
        className={cn(TOKEN_CELL, "truncate text-muted-foreground tabular-nums")}
        title={group.lastUsedAt ? TokenExpiry.formatDate(group.lastUsedAt) : undefined}
      >
        {relativeTime(group.lastUsedAt)}
      </TableCell>
      <TableCell className={TOKEN_CELL} />
    </TableRow>
  );
}

/** How many of the group still work, in the Expires column. */
const GroupLiveCell = ({ live }: { live: number }) => (
  <TableCell
    className={cn(TOKEN_CELL, "truncate tabular-nums", live === 0 && "text-muted-foreground")}
    data-testid={`${AREA}-group-live`}
  >
    {live === 0 ? "All ended" : `${live} live`}
  </TableCell>
);

/** "25 of 280 shown · Show 25 more", under an open group's members. */
const GroupMore = ({
  shown,
  total,
  onMore
}: {
  shown: number;
  total: number;
  onMore: () => void;
}) => (
  <TableRow className='border-border/50 bg-muted/30'>
    <TableCell colSpan={7} className={cn(TOKEN_CELL, "pl-6 text-muted-foreground")}>
      {shown} of {total} shown ·{" "}
      <button
        type='button'
        className='font-medium text-foreground underline-offset-2 hover:underline'
        onClick={onMore}
        data-testid={`${AREA}-group-more`}
      >
        Show {Math.min(STEP, total - shown)} more
      </button>
    </TableCell>
  </TableRow>
);

import AccessCell from "@/components/settings/SettingsDialog/sections/account/PersonalTokens/components/TokenRow/components/AccessCell";
import { TableCell } from "@/components/ui/shadcn/table";
import { cn } from "@/libs/shadcn/utils";
import {
  TOKEN_CELL,
  TokenExpiryCell,
  TokenLastUsedCell,
  TokenNameCell,
  TokenOwnerCell,
  TokenRevokeCell
} from "@/pages/admin/components/TokenList/TokenCells";
import { TokenListRow } from "@/pages/admin/components/TokenList/TokenListRow";
import {
  type TokenListColumn,
  TokenListTable
} from "@/pages/admin/components/TokenList/TokenListTable";
import type { Token } from "@/types/apiToken";
import { fromOxycLogin, standingHint, standingLabel } from "../standing";
import type { TokenEntry } from "../tokenGroups";
import { kindInfo, type TokenRow } from "../tokenRows";
import { KindCell, PublishTokenRow } from "./PublishTokenRow";
import { TokenGroupRow } from "./TokenGroupRow";
import { AREA } from "./tokensArea";

export { AREA };

/** Under this the table scrolls sideways instead of crushing every cell (a phone); the
 *  table is wider than it from a 1280px window up, so there Revoke stays in sight. */
const MIN_WIDTH = "min-w-240";

// Expires holds the longest fixed phrase, "Expired 10/30/2026" (an ending older than
// 30 days prints its date), and gets the room for it down to a 1280px window. Token,
// which already cuts a long name and says it on hover, gives that room.
const COLUMNS: TokenListColumn[] = [
  { label: "Token", className: "w-[24%]" },
  { label: "Kind", className: "w-[9%]" },
  { label: "Owner", className: "w-[14%]" },
  { label: "Reach" },
  { label: "Expires", className: "w-[15%]" },
  { label: "Last used", className: "w-[9%]" },
  { label: "Actions", className: "w-[9%]", align: "right", srOnly: true }
];

/**
 * Every token on one table, whatever minted it. The columns are what the three kinds
 * share — who holds it, what it reaches, when it stops — and the Kind column says which
 * of the three it is, so a lost laptop's staff token and a CI pipeline's publish token
 * are found in the same place.
 */
export function TokensTable({
  entries,
  fetched,
  limit,
  revokingKey,
  onRevoke,
  trailHref
}: {
  /** One page of lines: a token, or a folded group of one machine identity's tokens. */
  entries: TokenEntry[];
  /** How many rows the server returned before filtering — for the truncation note. */
  fetched: number;
  limit: number;
  revokingKey: string | null;
  onRevoke: (row: TokenRow) => void;
  trailHref?: (token: Token) => string;
}) {
  return (
    <TokenListTable
      area={AREA}
      columns={COLUMNS}
      className={MIN_WIDTH}
      fetched={fetched}
      limit={limit}
    >
      {entries.map((entry) => {
        if (entry.type === "group") {
          return (
            <TokenGroupRow
              key={entry.key}
              group={entry}
              revokingKey={revokingKey}
              onRevoke={onRevoke}
            />
          );
        }
        const row = entry.row;
        const key = entry.key;
        const revoking = revokingKey === key;
        return row.kind === "publish" ? (
          <PublishTokenRow
            key={key}
            token={row.token}
            revoking={revoking}
            onRevoke={() => onRevoke(row)}
          />
        ) : (
          <TokenListRow
            key={key}
            area={AREA}
            token={row.token}
            facts={
              row.kind === "standing"
                ? {
                    "data-token-kind": row.kind,
                    "data-token-staff": String(row.token.platform),
                    "data-token-partner": String(row.token.partner),
                    "data-token-all-access": String(row.token.all_access),
                    "data-token-oxyc-login": String(fromOxycLogin(row.token))
                  }
                : { "data-token-kind": row.kind }
            }
          >
            <TokenNameCell area={AREA} token={row.token} trailHref={trailHref?.(row.token)} />
            <KindCell label={kindInfo(row.kind).label} />
            <TokenOwnerCell token={row.token} testId={`${AREA}-owner`} />
            {row.kind === "standing" ? (
              <TableCell
                className={cn(TOKEN_CELL, "truncate")}
                title={standingHint(row.token)}
                data-testid={`${AREA}-reach`}
              >
                {standingLabel(row.token)}
              </TableCell>
            ) : (
              <TableCell className={TOKEN_CELL} data-testid={`${AREA}-reach`}>
                <AccessCell token={row.token} quiet={!row.live} />
              </TableCell>
            )}
            <TokenExpiryCell area={AREA} token={row.token} />
            <TokenLastUsedCell area={AREA} token={row.token} />
            <TokenRevokeCell
              area={AREA}
              token={row.token}
              revoking={revoking}
              onRevoke={() => onRevoke(row)}
            />
          </TokenListRow>
        );
      })}
    </TokenListTable>
  );
}

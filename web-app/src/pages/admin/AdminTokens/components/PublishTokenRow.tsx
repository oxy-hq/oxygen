import { Button } from "@/components/ui/shadcn/button";
import { TableCell, TableRow } from "@/components/ui/shadcn/table";
import { cn } from "@/libs/shadcn/utils";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import { TOKEN_CELL } from "@/pages/admin/components/TokenList/TokenCells";
import { relativeTime } from "@/pages/admin/utils";
import { TokenExpiry } from "@/services/api/tokenExpiry";
import type { PublishToken } from "@/types/publishTokens";
import { describeTokenName, publishOwner } from "../tokenGroups";
import { kindInfo, publishesAnythingForever, publishLive } from "../tokenRows";
import { AREA } from "./tokensArea";

/** What a publish token may publish, from the fields a server that knows sends. */
export function publishReach(token: PublishToken): string {
  if (token.app_ref) return `Publishes ${token.app_ref}`;
  if (token.app_id) return "Publishes one app";
  return "Publishes any custom app";
}

/** The Kind column's cell, shared by every row shape on this table. */
export const KindCell = ({ label }: { label: string }) => (
  <TableCell
    className={cn(TOKEN_CELL, "truncate text-muted-foreground")}
    data-testid={`${AREA}-kind`}
  >
    {label}
  </TableCell>
);

/**
 * A name cut at the column's width keeps its distinguishing part: an OIDC token leads with the
 * repo and quiets the workflow after it, and the whole name is on hover.
 */
export const TokenNameText = ({ name, prefix }: { name: string; prefix?: string }) => {
  const parts = describeTokenName(name);
  return (
    <span
      className='flex min-w-0 items-baseline gap-1.5'
      title={prefix ? `${name}\n${prefix}…` : name}
    >
      <span className='max-w-3/4 shrink-0 truncate font-medium'>{parts.lead}</span>
      {parts.tail ? (
        <span className='min-w-0 shrink truncate font-normal text-muted-foreground'>
          {parts.tail}
        </span>
      ) : null}
      {prefix ? (
        <span className='shrink-0 font-mono font-normal text-subtle-foreground text-xs'>
          {prefix}…
        </span>
      ) : null}
    </span>
  );
};

/** "in 12m" / "in 3h" / "in 5d": how long a live token has left. */
function untilLabel(iso: string): string {
  const minutes = Math.max(1, Math.ceil((new Date(iso).getTime() - Date.now()) / 60_000));
  if (minutes < 60) return `in ${minutes}m`;
  const hours = Math.ceil(minutes / 60);
  return hours < 48 ? `in ${hours}h` : `in ${Math.ceil(hours / 24)}d`;
}

const PublishExpiry = ({ token }: { token: PublishToken }) => {
  if (token.revoked) {
    return (
      <span>
        Revoked
        {token.revoked_at ? (
          <span className='ml-1.5 tabular-nums' title={TokenExpiry.formatDate(token.revoked_at)}>
            {relativeTime(token.revoked_at)}
          </span>
        ) : null}
      </span>
    );
  }
  if (publishesAnythingForever(token)) {
    return (
      <AdminToneTag
        problem={{ label: "Never expires · any app", tone: "warn" }}
        title='It publishes every app its minter can, until someone revokes it. Prefer trusted publishing (GitHub OIDC), or revoke it once CI no longer uses it.'
        data-testid={`${AREA}-forever`}
      />
    );
  }
  if (token.expires_at) {
    const ended = !publishLive(token);
    return (
      <span
        className={cn("tabular-nums", ended && "text-muted-foreground")}
        title={TokenExpiry.formatDate(token.expires_at)}
      >
        {ended
          ? `Expired ${relativeTime(token.expires_at)}`
          : `Expires ${untilLabel(token.expires_at)}`}
      </span>
    );
  }
  return <span className='text-muted-foreground'>Never</span>;
};

/**
 * A publish token in the shared columns. A person's names them as its owner; an OIDC exchange
 * names the machine, and its app. A live one that never expires and names no app is flagged.
 */
export function PublishTokenRow({
  token,
  revoking,
  onRevoke,
  nested = false
}: {
  token: PublishToken;
  revoking: boolean;
  onRevoke: () => void;
  /** A member of a folded group: indented under its group line. */
  nested?: boolean;
}) {
  const live = publishLive(token);
  const owner = publishOwner(token);
  return (
    <TableRow
      className={cn("border-border/50", !live && "text-muted-foreground", nested && "bg-muted/30")}
      data-testid={`${AREA}-row`}
      data-token-id={token.id}
      data-token-name={token.name}
      data-token-kind='publish'
      data-token-status={token.revoked ? "revoked" : live ? "active" : "expired"}
    >
      <TableCell className={cn(TOKEN_CELL, nested && "pl-6")} data-testid={`${AREA}-name`}>
        {nested ? (
          // Under its group every member shares the group's name; the prefix tells them apart.
          <span
            className='block truncate font-mono text-xs'
            title={`${token.name}\n${token.token_prefix}…`}
          >
            {token.token_prefix}…
          </span>
        ) : (
          <TokenNameText name={token.name} prefix={token.token_prefix} />
        )}
      </TableCell>
      <KindCell label={kindInfo("publish").label} />
      <TableCell className={cn(TOKEN_CELL, "truncate")} title={owner} data-testid={`${AREA}-owner`}>
        {owner}
      </TableCell>
      <TableCell className={cn(TOKEN_CELL, "truncate")} data-testid={`${AREA}-reach`}>
        {publishReach(token)}
      </TableCell>
      <TableCell className={cn(TOKEN_CELL, "truncate")} data-testid={`${AREA}-expiry`}>
        <PublishExpiry token={token} />
      </TableCell>
      <TableCell
        className={cn(TOKEN_CELL, "truncate text-muted-foreground tabular-nums")}
        title={token.last_used_at ? TokenExpiry.formatDate(token.last_used_at) : undefined}
        data-testid={`${AREA}-last-used`}
      >
        {relativeTime(token.last_used_at)}
      </TableCell>
      <TableCell className={cn(TOKEN_CELL, "text-right")}>
        {live && (
          <Button
            variant='ghost'
            size='sm'
            className='h-6 px-2 font-medium text-foreground/80 text-xs! hover:bg-destructive/10 hover:text-destructive focus-visible:text-destructive'
            disabled={revoking}
            onClick={onRevoke}
            aria-label={`Revoke ${token.name}`}
            data-testid={`${AREA}-revoke`}
          >
            {revoking ? "Revoking…" : "Revoke"}
          </Button>
        )}
      </TableCell>
    </TableRow>
  );
}

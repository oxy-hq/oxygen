import { KeyIcon, XIcon } from "@phosphor-icons/react";
import { Badge } from "@/components/ui/shadcn/badge";
import { Button } from "@/components/ui/shadcn/button";

/**
 * The token the log is narrowed to. The filter is an id; its name is read off a loaded row
 * that names the same token, and until one does the chip shows the start of the id.
 */
export function AuditTokenChip({
  tokenId,
  tokenName,
  onClear
}: {
  tokenId: string;
  tokenName: string | undefined;
  onClear: () => void;
}) {
  return (
    <Badge
      variant='secondary'
      className='h-8 gap-1.5 pr-1 font-normal text-xs'
      title={tokenId}
      data-testid='admin-audit-token-filter'
    >
      <KeyIcon className='size-3 text-muted-foreground' aria-hidden />
      <span className='text-muted-foreground'>Token</span>
      <span className={tokenName ? "font-medium" : "font-mono"}>
        {tokenName ?? tokenId.slice(0, 8)}
      </span>
      <Button
        variant='ghost'
        size='icon'
        className='size-5'
        onClick={onClear}
        aria-label='Show every token again'
        data-testid='admin-audit-token-filter-clear'
      >
        <XIcon className='size-3' />
      </Button>
    </Badge>
  );
}

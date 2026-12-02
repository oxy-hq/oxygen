import { CopyIcon } from "@phosphor-icons/react";
import { toast } from "sonner";
import { Badge } from "@/components/ui/shadcn/badge";
import { Button } from "@/components/ui/shadcn/button";
import type { OltpCredentials } from "@/services/api/oltp";

/**
 * A disclosed connection string: the DSN, whether it can write, and a copy button.
 *
 * Shared by the Connect panel and the OLTP browser's schema page, so a writable DSN is
 * marked the same way wherever it is handed out.
 */
export const OltpDsnResult = ({ credentials }: { credentials: OltpCredentials }) => (
  <div className='flex items-center gap-1.5' data-testid='admin-org-oltp-dsn'>
    <code className='min-w-0 flex-1 truncate rounded bg-muted px-1.5 py-1 font-mono text-xs'>
      {credentials.dsn}
    </code>
    <Badge variant={credentials.writable ? "destructive" : "secondary"}>
      {credentials.writable ? "WRITABLE" : "read-only"}
    </Badge>
    <Button
      size='sm'
      variant='ghost'
      className='size-6 shrink-0 p-0'
      onClick={() => {
        void navigator.clipboard.writeText(credentials.dsn);
        toast.success("Connection string copied");
      }}
      aria-label='Copy connection string'
    >
      <CopyIcon className='size-3' />
    </Button>
  </div>
);

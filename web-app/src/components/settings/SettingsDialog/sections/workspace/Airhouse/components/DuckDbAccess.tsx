import { CopyIcon } from "@phosphor-icons/react";
import type React from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/shadcn/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/shadcn/card";
import useMintAirhouseToken from "@/hooks/api/airhouse/useMintAirhouseToken";

interface DuckDbAccessProps {
  workspaceId: string | undefined;
}

/**
 * One step to read Airhouse from DuckDB: get a statement, paste it. The
 * statement holds a credential minted for the caller, so it is fetched on a
 * click and never kept: leaving the page loses it. Another click asks again,
 * and the server answers with the same credential while it is fresh and a new
 * one once it is close to expiring, so the button says "Refresh", not "new".
 */
export const DuckDbAccess: React.FC<DuckDbAccessProps> = ({ workspaceId }) => {
  const mint = useMintAirhouseToken(workspaceId);
  const minted = mint.data;
  const access = minted?.quack;

  const handleCopy = async (sql: string) => {
    try {
      await navigator.clipboard.writeText(sql);
      toast.success("Copied");
    } catch {
      toast.error("Failed to copy to clipboard");
    }
  };

  return (
    <Card data-testid='airhouse-duckdb'>
      <CardHeader>
        <CardTitle>Connect from DuckDB</CardTitle>
        <p className='text-muted-foreground text-md'>
          Read your data from DuckDB 2.0 or later. This connection can read and nothing more.
        </p>
      </CardHeader>
      <CardContent className='space-y-3'>
        {minted && access && (
          <>
            <div className='flex items-start gap-2'>
              <pre
                data-testid='airhouse-duckdb-sql'
                className='flex-1 overflow-x-auto rounded-md border bg-background p-3 font-mono text-xs'
              >
                {access.attach_sql}
              </pre>
              <Button
                variant='outline'
                size='sm'
                onClick={() => handleCopy(access.attach_sql)}
                aria-label='Copy the DuckDB statement'
                data-testid='airhouse-duckdb-copy'
              >
                <CopyIcon className='h-4 w-4' />
              </Button>
            </div>
            <p className='text-muted-foreground text-xs'>
              Paste it into DuckDB, then query <code>airhouse.&lt;schema&gt;.&lt;table&gt;</code>.
              It holds a password, so keep it to yourself. It stops working{" "}
              <span data-testid='airhouse-duckdb-expires'>
                {new Date(minted.expires_at).toLocaleString()}
              </span>
              .
            </p>
          </>
        )}
        {minted && !access && (
          <p className='text-muted-foreground text-md' data-testid='airhouse-duckdb-unavailable'>
            DuckDB connections are not available here yet.
          </p>
        )}
        {mint.isError && (
          <p className='text-destructive text-md' data-testid='airhouse-duckdb-error'>
            Could not get a connection. Try again.
          </p>
        )}
        <Button
          variant={access ? "outline" : "default"}
          size='sm'
          onClick={() => mint.mutate()}
          disabled={mint.isPending}
          data-testid='airhouse-duckdb-get'
        >
          {mint.isPending ? "Getting…" : access ? "Refresh" : "Get connection"}
        </Button>
      </CardContent>
    </Card>
  );
};

import { EnvelopeIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Checkbox } from "@/components/ui/shadcn/checkbox";
import { Table, TableBody, TableHead, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import { useMailMessages } from "@/hooks/api/customApps/useAppMailMessages";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "@/pages/admin/components/AdminTable";
import type { MailMessage, MailSearch, MailStateFilter } from "@/types/appMail";
import { BulkBar } from "./BulkBar";
import { MessageRow } from "./MessageRow";
import { MessagesFoot } from "./MessagesFoot";
import { refusalMessage } from "./mailModel";

const EMPTY: Record<MailStateFilter, string> = {
  held: "No mail is held.",
  failed: "No mail failed.",
  rejected: "No mail was rejected.",
  delivered: "No mail was delivered."
};

const emptyTitle = ({ state, q }: MailSearch): string => {
  if (q) return "No message matches.";
  return state ? EMPTY[state] : "No mail yet.";
};

export const MessageList = ({
  appId,
  environment,
  search,
  onOpen
}: {
  appId: string;
  environment: string;
  search: MailSearch;
  onOpen: (id: string) => void;
}) => {
  const query = useMailMessages(appId, environment, search);
  const messages = query.data?.pages.flatMap((page) => page.messages);
  const nothing = messages?.length === 0;
  return (
    <AdminAsync
      // Rows already read stay up when a later page fails; the foot says so.
      query={{
        isPending: query.isPending,
        isError: query.isError && !messages,
        data: messages,
        error: refusalMessage(query.error, ""),
        refetch: query.refetch
      }}
      noun='the messages'
      isEmpty={() => nothing && !query.hasNextPage}
      empty={
        <AdminEmptyState
          size='inline'
          icon={EnvelopeIcon}
          title={emptyTitle(search)}
          data-testid='apps-console-mail-messages-empty'
        />
      }
    >
      {(rows) => (
        <>
          {rows.length > 0 ? (
            <MessageTable appId={appId} environment={environment} rows={rows} onOpen={onOpen} />
          ) : null}
          <MessagesFoot list={query} shown={rows.length} />
        </>
      )}
    </AdminAsync>
  );
};

const MessageTable = ({
  appId,
  environment,
  rows,
  onOpen
}: {
  appId: string;
  environment: string;
  rows: MailMessage[];
  onOpen: (id: string) => void;
}) => {
  const [ticked, setTicked] = useState<ReadonlySet<string>>(new Set());
  const held = rows.filter((row) => row.state === "held").map((row) => row.id);
  // Only what is held and on screen now: a message that was released leaves the selection.
  const selected = held.filter((id) => ticked.has(id));
  const tick = (id: string, on: boolean) =>
    setTicked(new Set(on ? [...ticked, id] : [...ticked].filter((other) => other !== id)));
  const all = selected.length === held.length;

  return (
    <>
      <BulkBar
        appId={appId}
        environment={environment}
        selected={selected}
        onClear={() => setTicked(new Set())}
      />
      <Table data-testid='apps-console-mail-messages'>
        <TableHeader>
          <TableRow className={ADMIN_HEADER_ROW_CLASS}>
            {held.length > 0 ? (
              <TableHead className='w-6'>
                <Checkbox
                  checked={all || (selected.length > 0 && "indeterminate")}
                  onCheckedChange={() => setTicked(new Set(all ? [] : held))}
                  aria-label='Select all held messages shown'
                  data-testid='apps-console-mail-select-all'
                />
              </TableHead>
            ) : null}
            <AdminTh>Message</AdminTh>
            <AdminTh>When</AdminTh>
            <AdminTh align='right'>Files</AdminTh>
            <AdminTh>State</AdminTh>
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.map((message) => (
            <MessageRow
              key={message.id}
              message={message}
              selectable={held.length > 0}
              selected={ticked.has(message.id)}
              onSelect={(on) => tick(message.id, on)}
              onOpen={() => onOpen(message.id)}
            />
          ))}
        </TableBody>
      </Table>
    </>
  );
};

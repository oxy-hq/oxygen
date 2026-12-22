import { EnvelopeIcon } from "@phosphor-icons/react";
import { Table, TableBody, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import { useAppMail, useHeldMail } from "@/hooks/api/customApps/useAppMail";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "@/pages/admin/components/AdminTable";
import type { CustomApp } from "@/types/apps";
import { ConsolePanel } from "../../ConsolePanel";
import type { Scope } from "../pages/layout";
import { HeldMailRow } from "./HeldMailRow";

/** The messages the app did not get, newest first. */
export const HeldMailPanel = ({
  app,
  environment,
  scope
}: {
  app: CustomApp;
  environment: string;
  scope: Scope;
}) => {
  const held = useHeldMail(app.id, environment);
  const receiver = useAppMail(app.id, environment).data?.function ?? null;
  return (
    <ConsolePanel id='mail-held' title='Held' scope={scope}>
      <AdminAsync
        query={held}
        noun='the held mail'
        rows={2}
        isEmpty={(messages) => messages.length === 0}
        empty={
          <AdminEmptyState
            size='inline'
            icon={EnvelopeIcon}
            title='No mail is held.'
            data-testid='apps-console-mail-held-empty'
          />
        }
      >
        {(messages) => (
          <Table data-testid='apps-console-mail-held'>
            <TableHeader>
              <TableRow className={ADMIN_HEADER_ROW_CLASS}>
                <AdminTh>Message</AdminTh>
                <AdminTh>Why held</AdminTh>
                <AdminTh align='right'>Actions</AdminTh>
              </TableRow>
            </TableHeader>
            <TableBody>
              {messages.map((message) => (
                <HeldMailRow
                  key={message.id}
                  appId={app.id}
                  environment={environment}
                  receiver={receiver}
                  message={message}
                />
              ))}
            </TableBody>
          </Table>
        )}
      </AdminAsync>
    </ConsolePanel>
  );
};

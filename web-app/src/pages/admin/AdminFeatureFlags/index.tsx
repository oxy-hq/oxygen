import { FlagIcon } from "@phosphor-icons/react";
import { useCallback, useMemo, useState } from "react";
import { Card, CardContent } from "@/components/ui/shadcn/card";
import { Table, TableBody, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import { useAdminOrgOptions, useFeatureFlags } from "@/hooks/api/featureFlags";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "@/pages/admin/components/AdminTable";
import { AdminAsync } from "../components/AdminAsync";
import { AdminEmptyState } from "../components/AdminEmptyState";
import { AdminPage } from "../components/AdminPage";
import { FlagRow } from "./components/FlagRow";
import { PreviewCard } from "./PreviewCard";
import { RulesDialog } from "./RulesDialog";

export default function AdminFeatureFlags() {
  // Deliberately the whole query, not `data: flags = []`: that default made a failed
  // fetch render as "No feature flags defined." — a server that is down and a server
  // with nothing to report looked identical, on a page whose flags change behaviour
  // for every organization.
  const flags = useFeatureFlags();
  const { orgs } = useAdminOrgOptions();
  const names = useMemo(() => new Map(orgs.map((o) => [o.id, o.name])), [orgs]);
  const orgName = useCallback((id: string) => names.get(id), [names]);
  const [editingKey, setEditingKey] = useState<string | null>(null);
  const editing = flags.data?.find((f) => f.key === editingKey);

  return (
    <AdminPage width='wide' description='Which orgs get what.' data-testid='admin-feature-flags'>
      <AdminAsync
        query={flags}
        noun='feature flags'
        rows={5}
        isEmpty={(rows) => rows.length === 0}
        empty={
          <AdminEmptyState
            icon={FlagIcon}
            title='No feature flags defined.'
            description='Flags are declared in the backend; none are registered on this build.'
          />
        }
      >
        {(rows) => (
          <Card>
            <CardContent className='p-0'>
              <Table>
                <TableHeader>
                  <TableRow className={ADMIN_HEADER_ROW_CLASS}>
                    <AdminTh>Flag</AdminTh>
                    <AdminTh>Serving</AdminTh>
                    <AdminTh className='hidden sm:table-cell'>Changed</AdminTh>
                    <AdminTh align='right'>
                      <span className='sr-only'>Change</span>
                    </AdminTh>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {rows.map((flag) => (
                    <FlagRow
                      key={flag.key}
                      flag={flag}
                      orgName={orgName}
                      onChange={() => setEditingKey(flag.key)}
                    />
                  ))}
                </TableBody>
              </Table>
            </CardContent>
          </Card>
        )}
      </AdminAsync>

      <PreviewCard />

      {editing && (
        <RulesDialog key={editing.key} flag={editing} onClose={() => setEditingKey(null)} />
      )}
    </AdminPage>
  );
}

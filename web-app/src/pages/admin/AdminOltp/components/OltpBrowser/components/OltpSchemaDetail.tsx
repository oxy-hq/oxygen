import {
  AppWindowIcon,
  CircleNotchIcon,
  EyeIcon,
  EyeSlashIcon,
  FlowArrowIcon,
  ShieldWarningIcon,
  TableIcon
} from "@phosphor-icons/react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/shadcn/button";
import {
  useAdminOltpStatus,
  useOltpCredentials,
  useSetOltpVisibility
} from "@/hooks/api/oltp/useAdminOltp";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { AdminSectionLabel } from "@/pages/admin/components/AdminSectionLabel";
import { OltpDsnResult } from "@/pages/admin/components/OltpTenantPanel/components/OltpDsnResult";
import type { OltpConnectionInfo } from "@/services/api/oltp";

type SchemaInfo = OltpConnectionInfo["schemas"][number];

/**
 * One writer's schema: who owns it, the role that writes it, whether analytics can read
 * it, and its own write credential.
 *
 * **Everything on this page was already reachable, and that is the point.** The tenant
 * panel shows schemas as a strip of chips, and a schema's role, writer and DSN were three
 * different places on it. Here they are one page per schema, so walking a tenant's
 * writers with ↓ shows each one's facts in the same place.
 *
 * **Keyed per schema by its caller**: a revealed DSN belongs to the schema it was asked
 * for, and without the key one writer's credential stayed on screen under the next.
 *
 * Reads the org's full status (the fleet list carries no role or writer) — the same
 * query the Database page uses, so moving between them costs no second fetch.
 */
export const OltpSchemaDetail = ({ orgId, schema }: { orgId: string; schema: string }) => {
  const status = useAdminOltpStatus(orgId);
  return (
    <AdminAsync query={status} noun='the database status' rows={3}>
      {(data) => {
        const info = data.schemas.find((s) => s.schema === schema);
        return info ? (
          <SchemaPage orgId={orgId} database={data.database} info={info} />
        ) : (
          <AdminEmptyState
            icon={TableIcon}
            title={`No schema ${schema} in this database.`}
            description='It may have been dropped, or the link is from another org.'
            data-testid='admin-oltp-schema-missing'
          />
        );
      }}
    </AdminAsync>
  );
};

const SchemaPage = ({
  orgId,
  database,
  info
}: {
  orgId: string;
  database: string;
  info: SchemaInfo;
}) => {
  const writer = `${info.kind}:${info.writer_name}`;
  return (
    <div className='flex flex-col gap-5' data-testid='admin-oltp-schema-detail'>
      <SchemaHeader info={info} database={database} />
      <SchemaFacts info={info} writer={writer} />
      <SchemaAnalyticsAccess orgId={orgId} info={info} writer={writer} />
      <SchemaWriteCredential orgId={orgId} writer={writer} />
    </div>
  );
};

const SchemaHeader = ({ info, database }: { info: SchemaInfo; database: string }) => {
  const KindIcon = info.kind === "app" ? AppWindowIcon : FlowArrowIcon;
  return (
    <div className='flex items-center gap-2 border-border-subtle border-b pb-2'>
      <KindIcon className='size-3.5 shrink-0 text-muted-foreground' aria-hidden />
      <h2 className='truncate font-mono font-semibold text-md'>{info.schema}</h2>
      <span className='text-muted-foreground text-xs'>
        in <span className='font-mono'>{database}</span>
      </span>
    </div>
  );
};

const SchemaFacts = ({ info, writer }: { info: SchemaInfo; writer: string }) => (
  <dl className='grid grid-cols-[8rem_minmax(0,1fr)] gap-x-4 gap-y-1.5 text-xs'>
    <Fact label='Writer'>
      <span className='font-mono'>{writer}</span>
    </Fact>
    <Fact label='Kind'>{info.kind === "app" ? "Custom app" : "Airway pipeline"}</Fact>
    <Fact label='Role'>
      <span className='font-mono'>{info.role}</span>
    </Fact>
    <Fact label='Analytics'>
      {info.analytics_visible ? "The read-only analyst can read it" : "Hidden from the analyst"}
    </Fact>
  </dl>
);

const Fact = ({ label, children }: { label: string; children: ReactNode }) => (
  <>
    <dt className='text-muted-foreground'>{label}</dt>
    <dd className='min-w-0 truncate'>{children}</dd>
  </>
);

const SchemaAnalyticsAccess = ({
  orgId,
  info,
  writer
}: {
  orgId: string;
  info: SchemaInfo;
  writer: string;
}) => {
  const visibility = useSetOltpVisibility(orgId);
  const toggling = visibility.isPending && visibility.variables?.writer === writer;
  const visible = info.analytics_visible;
  const Glyph = toggling ? CircleNotchIcon : visible ? EyeSlashIcon : EyeIcon;
  return (
    <section className='flex flex-col gap-2' data-testid='admin-oltp-schema-analytics'>
      <AdminSectionLabel>Analytics access</AdminSectionLabel>
      <div className='flex flex-wrap items-center gap-2'>
        <Button
          size='sm'
          variant='outline'
          className='h-7 w-fit px-2'
          disabled={visibility.isPending}
          onClick={() => visibility.mutate({ writer, visible: !visible })}
          data-testid='admin-oltp-schema-toggle-visibility'
        >
          <Glyph className={toggling ? "size-3 animate-spin" : "size-3"} />
          {visible ? "Hide from analytics" : "Let analytics read it"}
        </Button>
        {/* The consequence, where you act on it. */}
        <span className='text-muted-foreground text-xs'>
          {info.kind === "app"
            ? "App schemas start hidden: live app state may be regulated."
            : "Agents and the SQL IDE read through the analyst."}
        </span>
      </div>
    </section>
  );
};

const SchemaWriteCredential = ({ orgId, writer }: { orgId: string; writer: string }) => {
  const credentials = useOltpCredentials(orgId);
  return (
    <section className='flex flex-col gap-2' data-testid='admin-oltp-schema-connect'>
      <AdminSectionLabel trailing='disclosure is logged'>Write credential</AdminSectionLabel>
      <Button
        size='sm'
        variant='outline'
        className='h-7 w-fit px-2'
        disabled={credentials.isPending}
        onClick={() => credentials.mutate(writer)}
        data-testid='admin-oltp-schema-reveal'
      >
        <ShieldWarningIcon className='size-3' />
        Reveal writer DSN
      </Button>
      {credentials.data && <OltpDsnResult credentials={credentials.data} />}
    </section>
  );
};

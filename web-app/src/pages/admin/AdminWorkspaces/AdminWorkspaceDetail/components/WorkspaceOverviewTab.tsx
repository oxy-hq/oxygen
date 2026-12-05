import {
  ArrowRightIcon,
  BuildingsIcon,
  CalendarDotsIcon,
  FolderOpenIcon,
  GitBranchIcon,
  UserIcon,
  UsersIcon
} from "@phosphor-icons/react";
import ROUTES from "@/libs/utils/routes";
import type { AdminWorkspaceDetail } from "@/services/api/adminTenants";
import { AdminDetailTabPanel } from "../../../components/AdminDetailTabs";
import { AdminEmptyState } from "../../../components/AdminEmptyState";
import { AdminLinkedList, AdminLinkedRow } from "../../../components/AdminLinkedRow";
import { AdminSectionLabel } from "../../../components/AdminSectionLabel";
import { AdminStatusPill } from "../../../components/AdminStatusPill";
import { roleTone, type TabId } from "./workspaceModel";

const Field = ({
  label,
  value,
  icon: Icon,
  mono = false
}: {
  label: string;
  value: React.ReactNode;
  icon?: React.ComponentType<{ className?: string }>;
  mono?: boolean;
}) => (
  <div className='grid grid-cols-[110px_1fr] items-center gap-3'>
    <span className='inline-flex items-center gap-1.5 text-muted-foreground text-xs'>
      {Icon ? <Icon className='size-3' /> : null}
      {label}
    </span>
    <span className={`truncate ${mono ? "font-mono text-xs" : "text-xs"}`}>{value}</span>
  </div>
);

const OrganizationSection = ({ detail }: { detail: AdminWorkspaceDetail }) => (
  <section className='space-y-3'>
    <AdminSectionLabel>Organization</AdminSectionLabel>
    {detail.org_id && detail.org_name ? (
      <AdminLinkedList>
        <AdminLinkedRow
          to={ROUTES.ADMIN.ORG_DETAIL(detail.org_id)}
          icon={BuildingsIcon}
          primary={detail.org_name}
          secondary={detail.org_slug ? `/${detail.org_slug}` : undefined}
          meta={<AdminStatusPill tone='info' label='Parent' />}
        />
      </AdminLinkedList>
    ) : (
      <AdminEmptyState
        size='inline'
        icon={BuildingsIcon}
        title='No parent organization'
        description='This workspace is not attached to any organization.'
      />
    )}

    <AdminSectionLabel className='mt-6'>Source</AdminSectionLabel>
    <div className='space-y-2.5 border border-border/60 bg-card p-4 text-xs'>
      <Field label='Path' icon={FolderOpenIcon} value={detail.path ?? "—"} mono />
      <Field label='Git remote' icon={GitBranchIcon} value={detail.git_remote_url ?? "—"} mono />
      <Field
        label='Last opened'
        icon={CalendarDotsIcon}
        value={detail.last_opened_at ? new Date(detail.last_opened_at).toLocaleString() : "Never"}
      />
    </div>
  </section>
);

const MembersSection = ({
  detail,
  onViewAll
}: {
  detail: AdminWorkspaceDetail;
  onViewAll: () => void;
}) => (
  <section className='space-y-3'>
    <AdminSectionLabel
      trailing={
        detail.members.length > 6 ? (
          <button
            type='button'
            onClick={onViewAll}
            className='font-semibold text-xs uppercase tracking-eyebrow hover:text-foreground'
          >
            View all <ArrowRightIcon className='inline size-3' aria-hidden />
          </button>
        ) : null
      }
    >
      Members
    </AdminSectionLabel>
    {detail.members.length === 0 ? (
      <AdminEmptyState
        size='inline'
        icon={UsersIcon}
        title='No direct members'
        description='Members of the parent organization may still have access via their org role.'
      />
    ) : (
      <AdminLinkedList>
        {detail.members.slice(0, 6).map((m) => (
          <AdminLinkedRow
            key={m.user_id}
            to={ROUTES.ADMIN.USER_DETAIL(m.user_id)}
            icon={UserIcon}
            primary={m.name || m.email}
            secondary={m.email}
            meta={<AdminStatusPill tone={roleTone(m.role)} label={m.role} />}
          />
        ))}
      </AdminLinkedList>
    )}
  </section>
);

/** Overview: the parent org and source on the left, the first members on the right. */
export const WorkspaceOverviewTab = ({
  detail,
  setTab
}: {
  detail: AdminWorkspaceDetail;
  setTab: (tab: TabId) => void;
}) => (
  <AdminDetailTabPanel>
    <div className='grid gap-6 lg:grid-cols-2'>
      <OrganizationSection detail={detail} />
      <MembersSection detail={detail} onViewAll={() => setTab("members")} />
    </div>
  </AdminDetailTabPanel>
);

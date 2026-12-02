import { CircleNotchIcon, RocketIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useCompileDetail } from "@/hooks/api/compiles";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { CopyableId } from "@/pages/admin/components/CopyableId";
import type { CompileDetail } from "@/services/api/compiles";
import { canPromote, revisionLabel } from "../../../compilesBrowserModel";
import { usePromoteRevision } from "../../../usePromoteRevision";
import { formatMs, formatRelative } from "../../../utils";
import { CompileDetailBody } from "../../CompileDetailBody";
import { StatusBadge } from "../../StatusBadge";
import { DetailFacts } from "./DetailFacts";

/**
 * One revision, in the pane: what it built and from where, the files it compiled and the
 * ones it failed on, and — when it is a ready main build the workspace is not serving —
 * the manual rollback. This is the timeline Sheet's content, now beside the history it
 * came from instead of over it.
 */
export const CompileRevisionDetail = ({
  revisionId,
  paused
}: {
  revisionId: string;
  paused: boolean;
}) => {
  const detail = useCompileDetail(revisionId, { paused });
  return (
    <AdminAsync query={detail} noun='this revision' skeleton={<Skeleton className='h-48' />}>
      {(data) => <RevisionDetailBody data={data} />}
    </AdminAsync>
  );
};

const RevisionDetailBody = ({ data }: { data: CompileDetail }) => {
  const promote = usePromoteRevision();
  return (
    <div className='flex min-w-0 flex-col gap-4' data-testid='admin-compiles-revision-detail'>
      <header className='flex items-start justify-between gap-3'>
        <div className='flex min-w-0 items-center gap-2'>
          <h2 className='truncate font-mono font-semibold text-md'>{revisionLabel(data)}</h2>
          <StatusBadge status={data.status} />
          {data.is_current_for_workspace ? (
            <span className='text-muted-foreground text-xs'>serving</span>
          ) : null}
        </div>
        {canPromote(data) ? (
          <Button
            size='sm'
            variant='outline'
            className='h-7 shrink-0 gap-1.5 text-xs'
            onClick={() => promote.promote(data.revision_id)}
            disabled={promote.isPending}
            data-testid='admin-compiles-revision-promote'
          >
            {promote.isPending ? (
              <CircleNotchIcon className='size-3 animate-spin' />
            ) : (
              <RocketIcon className='size-3' />
            )}
            Promote
          </Button>
        ) : null}
      </header>

      <DetailFacts
        testId='admin-compiles-revision-facts'
        facts={[
          { label: "Commit", value: <CopyableId value={data.git_sha} full /> },
          { label: "Branch", value: data.branch ?? "—" },
          { label: "Kind", value: data.kind },
          {
            label: "Files",
            value: `${data.file_count_compiled} compiled of ${data.file_count_seen} · ${data.file_count_failed} failed`
          },
          { label: "Started", value: formatRelative(data.started_at) },
          {
            label: "Duration",
            value: data.duration_ms === null ? "—" : formatMs(data.duration_ms)
          },
          { label: "Compiler", value: <span className='font-mono'>{data.compiler_version}</span> },
          { label: "Revision id", value: <CopyableId value={data.revision_id} /> }
        ]}
      />

      <CompileDetailBody data={data} isPending={false} />
    </div>
  );
};

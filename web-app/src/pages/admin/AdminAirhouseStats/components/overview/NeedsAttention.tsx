import { Link } from "react-router-dom";
import { cn } from "@/libs/shadcn/utils";
import type { Finding } from "@/services/api/airhouseMonitor";
import { AdminLinkedList } from "../../../components/AdminLinkedRow";
import { AdminSectionLabel } from "../../../components/AdminSectionLabel";
import { ADMIN_TONE } from "../../../components/adminTone";
import { formatCount } from "../../../utils";
import { attentionRows } from "../../monitorModel";
import { findingPath } from "../../monitorPages";

/**
 * What needs a person, and the first thing on the page. One row per finding, worst
 * first, each a link to where it can be looked into. Rows, not cards: the list is
 * read down, and a finding is a line, not an object.
 */
export const NeedsAttention = ({ findings }: { findings: Finding[] }) => {
  const { rows, more } = attentionRows(findings);
  return (
    <section data-testid='admin-airhouse-monitor-attention' className='space-y-2'>
      <AdminSectionLabel trailing={findings.length > 0 ? formatCount(findings.length) : undefined}>
        Needs attention
      </AdminSectionLabel>
      {findings.length === 0 ? (
        <p className='text-xs' data-testid='admin-airhouse-monitor-attention-empty'>
          Nothing needs attention.
        </p>
      ) : (
        <AdminLinkedList>
          {rows.map((finding) => (
            <Link
              key={`${finding.kind}-${finding.title}`}
              to={findingPath(finding.target)}
              data-testid={`admin-airhouse-monitor-finding-${finding.kind}`}
              className='flex items-baseline gap-2.5 px-3 py-2 text-xs transition-colors hover:bg-muted/40 focus-visible:bg-muted/40 focus-visible:outline-none'
            >
              <span
                aria-hidden
                className={cn(
                  "size-1.5 shrink-0 translate-y-px rounded-full",
                  ADMIN_TONE[finding.severity].dot
                )}
              />
              <span className='min-w-0 break-words'>
                <span className='font-medium'>{finding.title}</span>
                {finding.detail ? (
                  <span className='text-muted-foreground'> {finding.detail}</span>
                ) : null}
              </span>
              <span className='sr-only'>
                {finding.severity === "danger" ? "critical" : "warning"}
              </span>
            </Link>
          ))}
          {more > 0 ? (
            <p
              className='px-3 py-2 text-muted-foreground text-xs'
              data-testid='admin-airhouse-monitor-attention-more'
            >
              and {formatCount(more)} more
            </p>
          ) : null}
        </AdminLinkedList>
      )}
    </section>
  );
};

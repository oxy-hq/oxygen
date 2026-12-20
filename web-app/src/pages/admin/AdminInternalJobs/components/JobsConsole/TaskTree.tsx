import { cn } from "@/libs/utils/cn";
import type { TaskTreeNode } from "@/services/api/internalJobs";
import { statusTone } from "./statusTone";
import { shortId, statusLabel, treeLines } from "./tasksModel";

/** The tasks of one tree as a compact indented list, the task being read marked. */
export const TaskTree = ({ tree, currentId }: { tree: TaskTreeNode[]; currentId: string }) => (
  <div className='space-y-1.5' data-testid='admin-internal-jobs-timeline-tree'>
    <span className='font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow'>
      Task tree · {tree.length}
    </span>
    <ul className='space-y-0.5'>
      {treeLines(tree, currentId).map(({ node, depth, current }) => {
        const tone = statusTone(node.queue_status);
        return (
          <li
            key={node.task_id}
            className={cn("flex items-center gap-2 text-xs", current && "font-semibold")}
            style={{ paddingLeft: `${depth * 1}rem` }}
            data-testid={`admin-internal-jobs-timeline-tree-${node.task_id}`}
            aria-current={current ? "true" : undefined}
          >
            <span className={cn("size-1.5 shrink-0 rounded-full", tone.accent)} aria-hidden />
            <span className='font-mono' title={node.task_id}>
              {shortId(node.task_id)}
            </span>
            <span className={tone.text}>{statusLabel(node.queue_status)}</span>
            <span className='text-muted-foreground'>{node.task_type ?? "?"}</span>
            {current ? <span className='text-muted-foreground'>(this task)</span> : null}
          </li>
        );
      })}
    </ul>
  </div>
);

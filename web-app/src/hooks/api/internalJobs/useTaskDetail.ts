import { useQuery } from "@tanstack/react-query";
import { InternalJobsService } from "@/services/api/internalJobs";
import { internalJobsTaskKeys } from "./internalJobsKeys";

/** One task with its transition history and tree; fetched only while `enabled` (expanded). */
export const useTaskDetail = (taskId: string, enabled: boolean) =>
  useQuery({
    queryKey: internalJobsTaskKeys.taskDetail(taskId),
    queryFn: () => InternalJobsService.taskDetail(taskId),
    enabled
  });

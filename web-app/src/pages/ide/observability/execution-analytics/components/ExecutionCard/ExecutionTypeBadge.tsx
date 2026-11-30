import { DatabaseIcon, FlowArrowIcon, PlugIcon, RobotIcon, StackIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import { EXECUTION_TYPES, type ExecutionDetail } from "../../types";

const TYPE_ICONS: Record<ExecutionDetail["executionType"], typeof DatabaseIcon> = {
  semantic_query: StackIcon,
  omni_query: PlugIcon,
  sql_generated: DatabaseIcon,
  workflow: FlowArrowIcon,
  agent_tool: RobotIcon
};

interface ExecutionTypeBadgeProps {
  executionType: ExecutionDetail["executionType"];
}

export default function ExecutionTypeBadge({ executionType }: ExecutionTypeBadgeProps) {
  const typeInfo = EXECUTION_TYPES[executionType];
  const TypeIcon = TYPE_ICONS[executionType] ?? DatabaseIcon;

  return (
    <span
      className={cn(
        "inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 font-medium text-xs",
        typeInfo.bgColor,
        "text-foreground"
      )}
    >
      <TypeIcon className={cn("h-3.5 w-3.5", typeInfo.color)} />
      {typeInfo.label}
    </span>
  );
}

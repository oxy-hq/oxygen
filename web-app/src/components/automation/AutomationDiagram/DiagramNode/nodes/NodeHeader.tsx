import {
  ArrowsCounterClockwiseIcon,
  ArrowsSplitIcon,
  ChartBarIcon,
  CodeIcon,
  CornersInIcon,
  CornersOutIcon,
  DatabaseIcon,
  FileTextIcon,
  GitBranchIcon,
  GlobeIcon,
  GpsFixIcon,
  QuestionIcon,
  RobotIcon,
  WarningCircleIcon
} from "@phosphor-icons/react";
import type { ReactElement } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import TruncatedText from "@/components/TruncatedText";
import { Button } from "@/components/ui/shadcn/button";
import useCurrentProjectBranch from "@/hooks/useCurrentProjectBranch";
import { encodeBase64 } from "@/libs/encoding";
import ROUTES from "@/libs/utils/routes";
import {
  type AutomationTaskConfig,
  type NodeType,
  type TaskConfigWithId,
  TaskType
} from "@/stores/useAutomation";
import useCurrentOrg from "@/stores/useCurrentOrg";
import { headerHeight } from "../../layout/constants";
import { OmniIcon } from "./OmniIcon";

const nodeNameMap: Record<NodeType, string> = {
  agent: "Agent",
  execute_sql: "SQL",
  semantic_query: "Semantic Query",
  looker_query: "Looker Query",
  omni_query: "Omni Query",
  loop_sequential: "Loop sequential",
  formatter: "Formatter",
  workflow: "Sub-automation",
  conditional: "Conditional",
  "conditional-else": "Else",
  "conditional-if": "If",
  airway: "Airway"
};

const nodeIconMap: Record<NodeType, ReactElement> = {
  agent: <RobotIcon size={14} />,
  execute_sql: <CodeIcon size={14} />,
  loop_sequential: <ArrowsCounterClockwiseIcon size={14} />,
  formatter: <FileTextIcon size={14} />,
  workflow: <GitBranchIcon size={14} />,
  conditional: <ArrowsSplitIcon size={14} />,
  "conditional-else": <WarningCircleIcon size={14} />,
  "conditional-if": <QuestionIcon size={14} />,
  semantic_query: <GlobeIcon size={14} />,
  looker_query: <ChartBarIcon size={14} />,
  omni_query: <OmniIcon className='h-3.5 w-3.5' />,
  airway: <DatabaseIcon size={14} />
};

type Props = {
  name: string;
  type: NodeType;
  task?: TaskConfigWithId;
  expandable?: boolean;
  expanded?: boolean;
  onExpandClick?: () => void;
};

export const NodeHeader = ({ type, name, task, expandable, expanded, onExpandClick }: Props) => {
  const taskName = nodeNameMap[type];
  const taskIcon = nodeIconMap[type];
  return (
    <div
      className='flex w-full min-w-0 items-center gap-2'
      style={{
        height: headerHeight
      }}
    >
      <div className='flex min-w-0 items-center'>
        <div className='flex items-center justify-center bg-muted p-2 text-muted-foreground'>
          {taskIcon}
        </div>
      </div>
      <div className='flex min-w-0 flex-1 items-center'>
        <div className='flex min-w-0 flex-1 flex-col gap-1'>
          <div className='flex items-center'>
            <span className='truncate text-muted-foreground text-md'>{taskName}</span>
          </div>
          <div className='flex min-w-0 items-center'>
            <TruncatedText className='min-w-0 text-md'>{name}</TruncatedText>
          </div>
        </div>
        <div className='flex h-full items-center justify-start'>
          {expandable && (
            <Button className='p-1 ps-1 pe-1' variant='ghost' onClick={onExpandClick}>
              {expanded ? <CornersInIcon size={14} /> : <CornersOutIcon size={14} />}
            </Button>
          )}
          {type === TaskType.WORKFLOW && (
            <SubAutomationNavigateButton task={task as AutomationTaskConfig} />
          )}
        </div>
      </div>
    </div>
  );
};

type SubAutomationNavigateButtonProps = {
  task: AutomationTaskConfig;
};

const SubAutomationNavigateButton = ({ task }: SubAutomationNavigateButtonProps) => {
  const location = useLocation();
  const navigate = useNavigate();
  const { project } = useCurrentProjectBranch();
  const projectId = project.id;
  const orgSlug = useCurrentOrg((s) => s.org?.slug) ?? "";

  // The legacy per-task `subAutomationRunId` lookup is gone; child
  // sub-automations start fresh on click. Run selection happens on the
  // destination page itself via the run-history dropdown.
  const handleClick = () => {
    if (!projectId) return;
    const pathb64 = encodeBase64(task.src);
    let automationPath = ROUTES.ORG(orgSlug).WORKSPACE().WORKFLOW(pathb64).ROOT;
    const ideRoute = ROUTES.ORG(orgSlug).WORKSPACE().IDE.ROOT;
    if (location.pathname.startsWith(ideRoute)) {
      automationPath = ROUTES.ORG(orgSlug).WORKSPACE().IDE.FILES.FILE(pathb64);
    }
    navigate(automationPath);
  };

  return (
    <Button
      className='p-1 ps-1 pe-1'
      variant='ghost'
      title='Navigate to definition'
      onClick={handleClick}
    >
      <GpsFixIcon size={14} />
    </Button>
  );
};

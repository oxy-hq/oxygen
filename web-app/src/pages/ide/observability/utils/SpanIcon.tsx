import {
  ArrowClockwiseIcon,
  ChartBarIcon,
  CheckCircleIcon,
  ClipboardTextIcon,
  DatabaseIcon,
  DownloadSimpleIcon,
  FileTextIcon,
  FlowArrowIcon,
  FolderIcon,
  GlobeIcon,
  HashIcon,
  LightningIcon,
  MagnifyingGlassIcon,
  PlugIcon,
  PulseIcon,
  RobotIcon,
  RocketIcon,
  TargetIcon,
  WrenchIcon
} from "@phosphor-icons/react";

interface SpanIconProps {
  spanName: string;
  className?: string;
}

/**
 * Renders the appropriate Lucide icon for a span type
 */
// eslint-disable-next-line sonarjs/cognitive-complexity
export function SpanIcon({ spanName, className = "h-4 w-4" }: SpanIconProps) {
  if (spanName.startsWith("llm.")) {
    return <RobotIcon className={className} />;
  }

  // Tool execution
  if (spanName === "sql.execute") {
    return <DatabaseIcon className={className} />;
  }
  if (spanName === "validate_sql.execute") {
    return <CheckCircleIcon className={className} />;
  }
  if (spanName === "workflow.execute") {
    return <FlowArrowIcon className={className} />;
  }
  if (spanName === "retrieval.execute") {
    return <MagnifyingGlassIcon className={className} />;
  }
  if (spanName === "omni_query.execute") {
    return <PlugIcon className={className} />;
  }
  if (spanName === "visualize.execute") {
    return <ChartBarIcon className={className} />;
  }
  if (spanName === "create_data_app.execute") {
    return <FileTextIcon className={className} />;
  }
  if (spanName === "tool_launcher.execute") {
    return <RocketIcon className={className} />;
  }
  if (spanName === "semantic_query.execute") {
    return <MagnifyingGlassIcon className={className} />;
  }
  if (spanName === "tool_call.execute") {
    return <LightningIcon className={className} />;
  }
  if (spanName.startsWith("tool.")) {
    return <WrenchIcon className={className} />;
  }

  // Automation launcher operations
  if (spanName === "workflow.launcher.with_project") {
    return <FolderIcon className={className} />;
  }
  if (spanName === "workflow.launcher.get_global_context") {
    return <GlobeIcon className={className} />;
  }
  if (spanName === "workflow.launcher.launch") {
    return <RocketIcon className={className} />;
  }
  if (spanName.startsWith("workflow.launcher.")) {
    return <ClipboardTextIcon className={className} />;
  }

  if (spanName === "workflow.run_workflow") {
    return <FlowArrowIcon className={className} />;
  }

  // Automation task types
  if (spanName === "workflow.task.execute") {
    return <CheckCircleIcon className={className} />;
  }
  if (spanName.startsWith("workflow.task.agent.")) {
    return <TargetIcon className={className} />;
  }
  if (spanName.startsWith("workflow.task.semantic_query.")) {
    return <MagnifyingGlassIcon className={className} />;
  }
  if (spanName.startsWith("workflow.task.execute_sql.")) {
    return <DatabaseIcon className={className} />;
  }
  if (spanName.startsWith("workflow.task.omni_query.")) {
    return <PlugIcon className={className} />;
  }
  if (spanName.startsWith("workflow.task.loop.")) {
    return <ArrowClockwiseIcon className={className} />;
  }
  if (spanName.startsWith("workflow.task.formatter.")) {
    return <FileTextIcon className={className} />;
  }
  if (spanName.startsWith("workflow.task.sub_workflow.")) {
    return <ChartBarIcon className={className} />;
  }
  if (spanName.startsWith("workflow.task.")) {
    return <ClipboardTextIcon className={className} />;
  }

  // General automation operations
  if (spanName.startsWith("workflow.")) {
    return <FlowArrowIcon className={className} />;
  }

  if (spanName.startsWith("agent.")) {
    return <RobotIcon className={className} />;
  }

  // Analytics operations
  if (spanName === "analytics.run") {
    return <PulseIcon className={className} />;
  }
  if (spanName === "analytics.clarify") {
    return <MagnifyingGlassIcon className={className} />;
  }
  if (spanName === "analytics.execute") {
    return <DatabaseIcon className={className} />;
  }
  if (spanName === "analytics.interpret") {
    return <FileTextIcon className={className} />;
  }
  if (spanName === "analytics.tool") {
    return <WrenchIcon className={className} />;
  }
  if (spanName.startsWith("analytics.")) {
    return <PulseIcon className={className} />;
  }

  // Data operations
  if (spanName === "load") {
    return <DownloadSimpleIcon className={className} />;
  }
  if (spanName === "count_rows") {
    return <HashIcon className={className} />;
  }

  return <PulseIcon className={className} />;
}

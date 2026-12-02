import {
  ChartBarIcon,
  ChatCircleIcon,
  CodeIcon,
  DatabaseIcon,
  FlowArrowIcon,
  LightningIcon,
  QuestionIcon,
  RobotIcon
} from "@phosphor-icons/react";
import { createElement } from "react";

export const DAYS_OPTIONS = [
  { value: 7, label: "7d" },
  { value: 30, label: "30d" },
  { value: 90, label: "90d" }
] as const;

export type DaysValue = (typeof DAYS_OPTIONS)[number]["value"];

// Keys are lowercase to match what the backend stores in
// `observability_metric_usage.source_type` (see `SourceType::as_str()`
// in `oxy_api_observability::metrics::types`). Historical PascalCase aliases kept so older rows
// still render without crashing the detail page.
export const SOURCE_TYPE_CONFIG: Record<
  string,
  { label: string; color: string; bgColor: string; icon: React.ReactNode }
> = {
  agent: {
    label: "Agent",
    color: "text-chart-cat-1",
    bgColor: "bg-chart-cat-1/10 border-chart-cat-1/20",
    icon: createElement(RobotIcon, { className: "h-3.5 w-3.5" })
  },
  Agent: {
    label: "Agent",
    color: "text-chart-cat-1",
    bgColor: "bg-chart-cat-1/10 border-chart-cat-1/20",
    icon: createElement(RobotIcon, { className: "h-3.5 w-3.5" })
  },
  workflow: {
    label: "Automation",
    color: "text-chart-cat-2",
    bgColor: "bg-chart-cat-2/10 border-chart-cat-2/20",
    icon: createElement(FlowArrowIcon, { className: "h-3.5 w-3.5" })
  },
  Automation: {
    label: "Automation",
    color: "text-chart-cat-2",
    bgColor: "bg-chart-cat-2/10 border-chart-cat-2/20",
    icon: createElement(FlowArrowIcon, { className: "h-3.5 w-3.5" })
  },
  task: {
    label: "Task",
    color: "text-chart-cat-5",
    bgColor: "bg-chart-cat-5/10 border-chart-cat-5/20",
    icon: createElement(LightningIcon, { className: "h-3.5 w-3.5" })
  },
  analytics: {
    label: "Analytics",
    color: "text-chart-cat-3",
    bgColor: "bg-chart-cat-3/10 border-chart-cat-3/20",
    icon: createElement(ChartBarIcon, { className: "h-3.5 w-3.5" })
  }
};

export const CONTEXT_TYPE_CONFIG: Record<
  string,
  { label: string; color: string; bgColor: string; icon: React.ReactNode }
> = {
  SQL: {
    label: "SQL",
    color: "text-chart-cat-6",
    bgColor: "bg-chart-cat-6/10",
    icon: createElement(CodeIcon, { className: "h-3 w-3" })
  },
  sql: {
    label: "SQL",
    color: "text-chart-cat-6",
    bgColor: "bg-chart-cat-6/10",
    icon: createElement(CodeIcon, { className: "h-3 w-3" })
  },
  Question: {
    label: "Question",
    color: "text-chart-cat-1",
    bgColor: "bg-chart-cat-1/10",
    icon: createElement(QuestionIcon, { className: "h-3 w-3" })
  },
  question: {
    label: "Question",
    color: "text-chart-cat-1",
    bgColor: "bg-chart-cat-1/10",
    icon: createElement(QuestionIcon, { className: "h-3 w-3" })
  },
  Response: {
    label: "Response",
    color: "text-chart-cat-5",
    bgColor: "bg-chart-cat-5/10",
    icon: createElement(ChatCircleIcon, { className: "h-3 w-3" })
  },
  response: {
    label: "Response",
    color: "text-chart-cat-5",
    bgColor: "bg-chart-cat-5/10",
    icon: createElement(ChatCircleIcon, { className: "h-3 w-3" })
  },
  SemanticQuery: {
    label: "Semantic",
    color: "text-chart-cat-4",
    bgColor: "bg-chart-cat-4/10",
    icon: createElement(DatabaseIcon, { className: "h-3 w-3" })
  },
  semantic: {
    label: "Semantic",
    color: "text-chart-cat-4",
    bgColor: "bg-chart-cat-4/10",
    icon: createElement(DatabaseIcon, { className: "h-3 w-3" })
  }
};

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
export type ViewMode = "grid" | "list";

export const METRICS_PAGE_SIZE = 12;

export const SOURCE_TYPE_CONFIG: Record<
  string,
  { label: string; color: string; bgColor: string; icon: React.ReactNode }
> = {
  agent: {
    label: "Agent",
    color: "text-chart-cat-1",
    bgColor: "bg-chart-cat-1/10",
    icon: createElement(RobotIcon, { className: "h-4 w-4" })
  },
  workflow: {
    label: "Automation",
    color: "text-chart-cat-2",
    bgColor: "bg-chart-cat-2/10",
    icon: createElement(FlowArrowIcon, { className: "h-4 w-4" })
  },
  task: {
    label: "Task",
    color: "text-chart-cat-5",
    bgColor: "bg-chart-cat-5/10",
    icon: createElement(LightningIcon, { className: "h-4 w-4" })
  },
  analytics: {
    label: "Analytics",
    color: "text-chart-cat-3",
    bgColor: "bg-chart-cat-3/10",
    icon: createElement(ChartBarIcon, { className: "h-4 w-4" })
  }
};

export const CONTEXT_TYPE_CONFIG: Record<
  string,
  { label: string; color: string; bgColor: string; icon: React.ReactNode }
> = {
  sql: {
    label: "SQL",
    color: "text-chart-cat-6",
    bgColor: "bg-chart-cat-6/10",
    icon: createElement(CodeIcon, { className: "h-4 w-4" })
  },
  question: {
    label: "Question",
    color: "text-chart-cat-1",
    bgColor: "bg-chart-cat-1/10",
    icon: createElement(QuestionIcon, { className: "h-4 w-4" })
  },
  response: {
    label: "Response",
    color: "text-chart-cat-5",
    bgColor: "bg-chart-cat-5/10",
    icon: createElement(ChatCircleIcon, { className: "h-4 w-4" })
  },
  semantic: {
    label: "Semantic",
    color: "text-chart-cat-4",
    bgColor: "bg-chart-cat-4/10",
    icon: createElement(DatabaseIcon, { className: "h-4 w-4" })
  }
};

export function getRankColor(rank: number): string {
  if (rank === 1) return "bg-chart-seq-4";
  if (rank <= 3) return "bg-chart-seq-3";
  return "bg-chart-seq-2";
}

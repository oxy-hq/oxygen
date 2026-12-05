import type { AdminStatusTone } from "../../../components/AdminStatusPill";

export type TabId = "overview" | "health" | "members" | "factory" | "settings";

export const isTabId = (v: string | null): v is TabId =>
  v === "overview" || v === "health" || v === "members" || v === "factory" || v === "settings";

export const ageDays = (iso: string) =>
  Math.max(0, Math.floor((Date.now() - new Date(iso).getTime()) / 86_400_000));

const STATUS_MAP: Record<string, { tone: AdminStatusTone; label: string }> = {
  ready: { tone: "ok", label: "Ready" },
  cloning: { tone: "warn", label: "Cloning" },
  failed: { tone: "danger", label: "Failed" },
  not_oxy_project: { tone: "muted", label: "Not Oxy" }
};

export const workspaceStatus = (status: string): { tone: AdminStatusTone; label: string } =>
  STATUS_MAP[status] ?? { tone: "muted" as const, label: status };

export const roleTone = (role: string): "ok" | "info" | "muted" =>
  role.toLowerCase() === "owner" ? "ok" : role.toLowerCase() === "admin" ? "info" : "muted";

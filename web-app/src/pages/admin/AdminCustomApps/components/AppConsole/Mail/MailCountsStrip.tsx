import { useMailCounts } from "@/hooks/api/customApps/useAppMailMessages";
import { AdminKpiStrip } from "@/pages/admin/components/AdminKpiStrip";
import { formatCount } from "@/pages/admin/utils";
import type { MailCounts, MailCountsWindow } from "@/types/appMail";

const COUNTS: { id: keyof MailCountsWindow; label: string }[] = [
  { id: "received", label: "Received" },
  { id: "held", label: "Held" },
  { id: "rejected", label: "Rejected" },
  { id: "failed", label: "Failed" }
];

/** `capped` means there was too much mail to count it all: the number is "at least". */
const atLeast = (count: number, { capped }: MailCounts) =>
  `${formatCount(count)}${capped ? "+" : ""}`;

/** How much mail came in: the last day large, the last 7 days under it. */
export const MailCountsStrip = ({ appId, environment }: { appId: string; environment: string }) => {
  const { data, isPending, isError } = useMailCounts(appId, environment);
  const caption = (id: keyof MailCountsWindow) => {
    if (data) return `24h · ${atLeast(data.week[id], data)} in 7 days`;
    return isError ? "Couldn't count" : "24h";
  };
  return (
    <AdminKpiStrip
      data-testid='apps-console-mail-counts'
      items={COUNTS.map(({ id, label }) => ({
        id,
        label,
        value: data ? atLeast(data.day[id], data) : null,
        caption: caption(id),
        loading: isPending,
        quiet: data?.day[id] === 0,
        tone: id === "failed" && data?.day.failed ? ("danger" as const) : undefined
      }))}
    />
  );
};

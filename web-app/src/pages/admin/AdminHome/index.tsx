import {
  ArrowRightIcon,
  CheckIcon,
  MinusIcon,
  ShieldCheckIcon,
  WarningIcon
} from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import { cn } from "@/libs/shadcn/utils";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { AdminPage } from "@/pages/admin/components/AdminPage";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import { rankFindings } from "./findings";
import { useHomeReports } from "./useHomeReports";

/**
 * `/admin` — what the operator sees on arrival.
 *
 * It used to redirect to Custom apps, so the console had no answer to the question people
 * actually open it with: *does anything need me right now?* Answering it meant visiting
 * Workspace health, Internal jobs, Compiles, Apps and the tenant directories in turn and
 * holding five partial pictures in your head. This page asks all of them at once and
 * ranks what comes back. (The tenant directories had a page of their own, the Operator
 * overview — a second "does anything need me", reached only from a link here.)
 *
 * Two rules keep it honest:
 *
 * - **Good news is quiet.** A source with nothing wrong collapses to one line. Giving
 *   "all clear" the same weight as an outage is how a status page stops being read.
 * - **Never show a room you cannot enter.** Each source is gated on the same capability
 *   its nav entry declares, so a narrower staff role sees a shorter page rather than a
 *   column of 403s.
 */
export default function AdminHome() {
  const { reports, loading } = useHomeReports();
  const findings = rankFindings(reports);
  const clear = reports.filter((r) => r.findings.length === 0);
  const unanswered = clear.filter((r) => r.okTone === "unknown").length;

  return (
    <AdminPage
      description={homeDescription(loading, findings.length, unanswered)}
      data-testid='admin-home'
    >
      {findings.length > 0 ? (
        <ul className='space-y-2' data-testid='admin-home-findings'>
          {findings.map((f) => {
            const tone = ADMIN_TONE[f.tone];
            return (
              <li key={`${f.source.key}-${f.id}`}>
                <Link
                  to={f.to}
                  data-testid={`admin-home-finding-${f.id}`}
                  className={cn(
                    "group flex items-center gap-3 border p-3 transition-colors",
                    tone.bg,
                    "border-transparent ring-1 ring-inset hover:border-foreground/20",
                    tone.ring
                  )}
                >
                  <span className={cn("size-2 shrink-0 rounded-full", tone.dot)} aria-hidden />
                  <span className='min-w-0 flex-1'>
                    <span className={cn("font-medium text-xs", tone.text)}>{f.title}</span>
                    <span className='ml-2 text-muted-foreground text-xs'>{f.detail}</span>
                    {/* On a phone the page's name goes under the finding: beside it, its
                        column squeezed the finding to three words a line. */}
                    <span className='font-semibold mt-1 block text-xs text-muted-foreground uppercase tracking-eyebrow sm:hidden'>
                      {f.source.label}
                    </span>
                  </span>
                  <span className='font-semibold hidden shrink-0 text-xs text-muted-foreground uppercase tracking-eyebrow sm:inline'>
                    {f.source.label}
                  </span>
                  <ArrowRightIcon className='size-3 shrink-0 text-muted-foreground transition-transform group-hover:translate-x-0.5' />
                </Link>
              </li>
            );
          })}
        </ul>
      ) : null}

      {reports.length === 0 ? (
        // A staff grant that reaches none of the four operational surfaces. Rare, but the
        // alternative is a blank page that looks broken rather than correctly narrow.
        <AdminEmptyState
          icon={ShieldCheckIcon}
          title='Nothing to monitor with this grant.'
          description='Your platform grant does not reach workspace health, internal jobs, compiles, custom apps, OLTP, Airhouse or the tenant directories. The rail shows everything you can open.'
        />
      ) : null}

      {clear.length > 0 ? (
        <section data-testid='admin-home-clear' className='space-y-1'>
          {findings.length > 0 ? (
            <p className='font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow'>
              Otherwise clear
            </p>
          ) : null}
          <ul className='divide-y divide-border/60 overflow-hidden border border-border/60'>
            {clear.map((r) => (
              <li key={r.key}>
                <Link
                  to={r.to}
                  data-testid={`admin-home-clear-${r.key}`}
                  className='flex items-center gap-2.5 px-3 py-2 transition-colors hover:bg-muted/40'
                >
                  {r.okTone === "unknown" ? (
                    <WarningIcon
                      className={cn("size-3 shrink-0", ADMIN_TONE.warn.text)}
                      aria-hidden
                    />
                  ) : r.okTone === "muted" ? (
                    <MinusIcon
                      className={cn("size-3 shrink-0", ADMIN_TONE.muted.text)}
                      aria-hidden
                    />
                  ) : (
                    <CheckIcon className={cn("size-3 shrink-0", ADMIN_TONE.ok.text)} aria-hidden />
                  )}
                  <span className='w-40 shrink-0 font-medium text-xs'>{r.label}</span>
                  <span className='min-w-0 flex-1 truncate text-muted-foreground text-xs'>
                    {loading ? "Checking…" : r.ok}
                  </span>
                </Link>
              </li>
            ))}
          </ul>
        </section>
      ) : null}
    </AdminPage>
  );
}

/** The one line under the title: still checking, how many things, or nothing (and who didn't answer). */
function homeDescription(loading: boolean, findings: number, unanswered: number): string {
  if (loading) return "Checking the fleet…";
  if (findings > 0)
    return `${findings} thing${findings === 1 ? "" : "s"} need attention, worst first.`;
  // "Nothing needs attention" is a claim, and it needs every source to have answered
  // before it can be made.
  if (unanswered > 0) {
    return `Nothing needs attention among the sources that answered — ${unanswered} could not be checked.`;
  }
  return "Nothing needs attention right now.";
}

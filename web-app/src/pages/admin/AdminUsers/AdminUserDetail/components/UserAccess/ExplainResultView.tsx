import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { ExplainResult } from "@/types/accessControl";
import { explainView } from "./explainModel";

/**
 * The answer, all at once: Allowed or Denied (ink, with Denied in the danger tone), the
 * sentence on who the ring admits, then the facts behind it and the caveats.
 */
export const ExplainResultView = ({ result }: { result: ExplainResult }) => {
  const view = explainView(result);
  return (
    <div
      className='space-y-2 border-border-subtle border-t pt-3'
      data-testid='admin-explain-result'
    >
      <div className='flex flex-wrap items-baseline gap-x-3'>
        <span
          className={cn(
            "font-semibold text-md",
            view.verdict === "Denied" ? ADMIN_TONE.danger.text : "text-foreground"
          )}
          data-testid='admin-explain-verdict'
        >
          {view.verdict}
        </span>
        <span className='font-mono text-muted-foreground text-xs'>{view.ring}</span>
      </div>
      {view.admits ? (
        <p className='text-xs' data-testid='admin-explain-admits'>
          {view.admits}
        </p>
      ) : null}
      {view.sections.map((section) => (
        <div key={section.id} data-testid={`admin-explain-${section.id}`}>
          <div className='text-subtle-foreground text-xs'>{section.title}</div>
          <ul className='text-xs'>
            {section.facts.map((f) => (
              <li key={f.fact} title={f.fact}>
                {f.label}
              </li>
            ))}
          </ul>
        </div>
      ))}
      {view.caveats.length > 0 && (
        <ul
          className='space-y-0.5 text-muted-foreground text-xs'
          data-testid='admin-explain-caveats'
        >
          {view.caveats.map((c) => (
            <li key={c}>{c}</li>
          ))}
        </ul>
      )}
    </div>
  );
};

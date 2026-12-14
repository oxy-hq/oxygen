import { ChatCircleTextIcon } from "@phosphor-icons/react";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";

/** A survey as `oxy-app.json` declares one: shown on a screen after a few seconds. */
const EXAMPLE = `"insights": { "surveys": [{ "id": "checklist-ease", "trigger": { "screen": "/checklists", "delaySeconds": 5 },
  "questions": [ { "id": "ease", "type": "stars", "prompt": "How easy was today's checklist?" },
                 { "id": "why", "type": "text", "prompt": "What made it hard?", "showIf": { "question": "ease", "atMost": 3 } } ] }] }`;

/** No answers in 90 days: what a survey is and how an app asks one. */
export const FeedbackEmpty = () => (
  <AdminEmptyState
    icon={ChatCircleTextIcon}
    title='No survey answers in the last 90 days.'
    description='An app asks the people using it short questions by declaring surveys in oxy-app.json and republishing:'
    action={
      <div className='flex max-w-full flex-col items-stretch gap-2 text-left'>
        <pre
          className='max-w-full overflow-x-auto bg-muted/40 px-3 py-2 font-mono text-[11px] text-muted-foreground leading-relaxed'
          data-testid='admin-app-feedback-example'
        >
          {EXAMPLE}
        </pre>
        <p className='text-center text-muted-foreground text-xs'>
          An app can also open one itself with{" "}
          <code className='font-mono'>window.oxySurvey.show("checklist-ease")</code>.
        </p>
      </div>
    }
    data-testid='admin-app-feedback-empty'
  />
);

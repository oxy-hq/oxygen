import { PRODUCTION } from "@/types/appEnvironments";
import type { CustomApp } from "@/types/apps";
import { environmentLabel } from "../../AppDetail/components/Secrets/environmentLabel";
import { ConsolePanel } from "../../ConsolePanel";
import { QuestionSummary } from "./QuestionSummary";
import type { SurveySummary } from "./surveyStats";

/** Survey answers are kept for production only, so every survey panel is production's. */
const PRODUCTION_SCOPE = { label: environmentLabel(PRODUCTION) };

/** One survey: how often it was answered and closed, then each question summed. */
export const SurveyPanel = ({ app, survey }: { app: CustomApp; survey: SurveySummary }) => {
  const scales = survey.questions.filter((q) => q.kind !== "text");
  const texts = survey.questions.filter((q) => q.kind === "text");
  return (
    <ConsolePanel
      id={`survey-${survey.id}`}
      title={survey.id}
      scope={PRODUCTION_SCOPE}
      info='The survey by its id in oxy-app.json. A question type is read from its answers: 0–10 is NPS, 1–5 is stars, 1 / 0 is thumbs, anything typed is text.'
      actions={
        <span
          className='text-muted-foreground text-xs tabular-nums'
          data-testid={`admin-app-feedback-${survey.id}-counts`}
        >
          {survey.responses.toLocaleString()} {survey.responses === 1 ? "response" : "responses"} ·{" "}
          {Math.round(survey.dismissedShare * 100)}% dismissed
        </span>
      }
    >
      {survey.questions.length === 0 ? (
        <p className='text-muted-foreground text-xs'>
          Everyone who saw it closed it before answering.
        </p>
      ) : (
        <div className='flex flex-col gap-4'>
          {scales.length > 0 ? (
            <div className='@container'>
              <div className='grid gap-4 @2xl:grid-cols-2'>
                {scales.map((q) => (
                  <QuestionSummary key={q.id} app={app} question={q} />
                ))}
              </div>
            </div>
          ) : null}
          {texts.map((q) => (
            <QuestionSummary key={q.id} app={app} question={q} />
          ))}
        </div>
      )}
    </ConsolePanel>
  );
};

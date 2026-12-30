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
      info='The survey by its id in oxy-app.json, each question summed as the type oxy-app.json gives it. A question the app no longer declares is read from its answers: 6–10, or 0 beside 2–5, is NPS; true / false is thumbs; anything typed is text. Answers that fit more than one type, such as only 1s, are shown as given.'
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

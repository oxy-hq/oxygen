import { InfoIcon } from "@phosphor-icons/react";
import { useMemo } from "react";
import {
  SURVEY_DAYS,
  SURVEY_LIMIT,
  useAppSurveyAnswers
} from "@/hooks/api/customApps/useAppSurveys";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminKpiStrip } from "@/pages/admin/components/AdminKpiStrip";
import type { CustomApp } from "@/types/apps";
import { FeedbackEmpty } from "./FeedbackEmpty";
import { SurveyPanel } from "./SurveyPanel";
import { surveysOf } from "./surveyStats";

/**
 * What people said when the app asked them: every survey declared in `oxy-app.json`,
 * summed per question, over the last 90 days. Answers are usage events (`oxy-survey`),
 * so they are read the way the Activity page reads events.
 */
export const FeedbackPage = ({ app }: { app: CustomApp }) => {
  const answers = useAppSurveyAnswers(app.id);
  const surveys = useMemo(() => surveysOf(answers.data ?? []), [answers.data]);
  const shown = surveys.reduce((n, s) => n + s.shown, 0);
  const responses = surveys.reduce((n, s) => n + s.responses, 0);

  return (
    <div className='flex flex-col gap-3' data-testid='apps-console-page-feedback'>
      <AdminAsync
        query={answers}
        noun="this app's survey answers"
        rows={3}
        isEmpty={() => surveys.length === 0}
        empty={<FeedbackEmpty />}
      >
        {(rows) => (
          <>
            <AdminKpiStrip
              data-testid='admin-app-feedback-kpis'
              items={[
                {
                  id: "surveys",
                  label: "Surveys",
                  value: surveys.length,
                  caption: `last ${SURVEY_DAYS} days`
                },
                {
                  id: "responses",
                  label: "Responses",
                  value: responses.toLocaleString(),
                  caption: "answered to the end"
                },
                {
                  id: "dismissed",
                  label: "Dismissed",
                  value: shown ? `${Math.round(((shown - responses) / shown) * 100)}%` : null,
                  caption: "closed before the end",
                  quiet: shown === responses
                }
              ]}
            />
            {surveys.map((s) => (
              <SurveyPanel key={s.id} app={app} survey={s} />
            ))}
            {rows.length >= SURVEY_LIMIT ? (
              <p
                className='flex items-start gap-1.5 bg-muted/40 px-3 py-2 text-xs'
                data-testid='admin-app-feedback-capped'
              >
                <InfoIcon className='mt-0.5 size-3 shrink-0 text-muted-foreground' aria-hidden />
                Reading the newest {SURVEY_LIMIT.toLocaleString()} answers of the last {SURVEY_DAYS}{" "}
                days.
              </p>
            ) : null}
          </>
        )}
      </AdminAsync>
    </div>
  );
};

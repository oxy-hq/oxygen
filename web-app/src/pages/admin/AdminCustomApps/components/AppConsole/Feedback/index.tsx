import { InfoIcon } from "@phosphor-icons/react";
import { useMemo } from "react";
import { useAppBuildManifest } from "@/hooks/api/customApps/useAppBuildManifest";
import {
  SURVEY_DAYS,
  SURVEY_LIMIT,
  useAppSurveyAnswers
} from "@/hooks/api/customApps/useAppSurveys";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminKpiStrip } from "@/pages/admin/components/AdminKpiStrip";
import { PRODUCTION } from "@/types/appEnvironments";
import type { CustomApp } from "@/types/apps";
import { environmentLabel } from "../../AppDetail/components/Secrets/environmentLabel";
import { FeedbackEmpty } from "./FeedbackEmpty";
import { SurveyPanel } from "./SurveyPanel";
import { definitionsOf } from "./surveyDefinitions";
import { surveysOf } from "./surveyStats";

/**
 * What people said when the app asked them: every survey declared in `oxy-app.json`,
 * summed per question, over the last 90 days. Answers are usage events (`oxy-survey`),
 * so they are read the way the Activity page reads events: production's only, whatever
 * `environment` the console's strip is on. The page says so when the strip is elsewhere,
 * each survey panel is marked Production, and an answer's session opens in production.
 *
 * Each question is summed as the type the production build's `oxy-app.json` gives it, so
 * the page waits for that file as well as the answers: summed first and corrected after,
 * one star would show as a thumbs up until it arrived.
 */
export const FeedbackPage = ({ app, environment }: { app: CustomApp; environment: string }) => {
  const answers = useAppSurveyAnswers(app.id);
  // `null` when the file could not be read: every question is then read from its
  // answers (`surveyStats.inferKind`).
  const manifest = useAppBuildManifest(app);
  const surveys = useMemo(
    () =>
      surveysOf(answers.data ?? [], manifest.data == null ? null : definitionsOf(manifest.data)),
    [answers.data, manifest.data]
  );
  const read = {
    data: answers.data,
    isPending: answers.isPending || manifest.isLoading,
    isError: answers.isError,
    error: answers.error,
    refetch: answers.refetch
  };
  const shown = surveys.reduce((n, s) => n + s.shown, 0);
  const responses = surveys.reduce((n, s) => n + s.responses, 0);

  return (
    <div className='flex flex-col gap-3' data-testid='apps-console-page-feedback'>
      {environment === PRODUCTION ? null : <ProductionOnly environment={environment} />}
      <AdminAsync
        query={read}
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

/** Said above the answers when the strip is on another environment than the one they are from. */
const ProductionOnly = ({ environment }: { environment: string }) => (
  <p
    className='flex items-start gap-1.5 bg-muted/40 px-3 py-2 text-xs'
    data-testid='admin-app-feedback-production-only'
  >
    <InfoIcon className='mt-0.5 size-3 shrink-0 text-muted-foreground' aria-hidden />
    Survey answers are kept for production only, so these are production&rsquo;s, not{" "}
    {environmentLabel(environment)}&rsquo;s, and their sessions open in production.
  </p>
);

import { useQuery } from "@tanstack/react-query";
import { CustomAppsService } from "@/services/api/customApps";
import { sessionInsightsKeys } from "./sessionInsightsKeys";

/** The usage event a survey answer is stored as (`crates/custom-apps/api-serve/src/surveys`). */
export const SURVEY_EVENT = "oxy-survey";
export const SURVEY_DAYS = 90;
/** Answers read at once: the newest of a busy survey, all of a quiet one. */
export const SURVEY_LIMIT = 1000;

/**
 * An app's survey answers over the last 90 days, newest first, through the same
 * activity route the Activity page's events drill-down reads.
 */
export const useAppSurveyAnswers = (appId: string) =>
  useQuery({
    queryKey: sessionInsightsKeys.surveyAnswers(appId, SURVEY_DAYS),
    queryFn: () =>
      CustomAppsService.activityEventOccurrences(appId, SURVEY_EVENT, SURVEY_DAYS, SURVEY_LIMIT),
    enabled: !!appId,
    staleTime: 30_000
  });

import { useQuery } from "@tanstack/react-query";
import { AppFormsService } from "@/services/api/appForms";
import { sessionInsightsKeys } from "./sessionInsightsKeys";

/** The forms people used over the last `hours`, busiest first. */
export const useAppForms = (
  orgSlug: string,
  appSlug: string,
  query: { hours: number; environment: string }
) =>
  useQuery({
    queryKey: sessionInsightsKeys.forms(orgSlug, appSlug, query),
    queryFn: () => AppFormsService.forms(orgSlug, appSlug, query),
    enabled: !!orgSlug && !!appSlug,
    staleTime: 60_000,
    retry: false
  });

/** How each field of one form was used; idle until a form is picked. */
export const useFormFields = (
  orgSlug: string,
  appSlug: string,
  query: { hours: number; environment: string; path: string; form: string } | null
) =>
  useQuery({
    queryKey: sessionInsightsKeys.formFields(
      orgSlug,
      appSlug,
      query ?? { hours: 0, environment: "", path: "", form: "" }
    ),
    queryFn: () => AppFormsService.fields(orgSlug, appSlug, query as NonNullable<typeof query>),
    enabled: !!orgSlug && !!appSlug && query !== null,
    staleTime: 60_000,
    retry: false
  });

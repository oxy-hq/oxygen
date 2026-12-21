import { appSlugPath } from "./appReplays";
import { apiClient } from "./axios";
import { environmentParams } from "./customApps";

/**
 * Form analytics of a custom app, from its session recordings
 * (`crates/custom-apps/api-serve/src/replay/forms.rs`): which forms people start and
 * submit, and how each field of one form is used. The recorder reports a field when
 * it is left, with the time spent and whether it held something, never its value.
 */

/** A form people used over the window. */
export interface FormSummary {
  /** The screen it is on, base path stripped. */
  path: string;
  /** The form's name as the recorder read it; empty for fields outside a `<form>`. */
  form: string;
  /** Sessions that focused one of its fields. */
  started: number;
  /** Sessions that submitted it. */
  submitted: number;
  /**
   * Whether anything on this screen said a form was done over the window: a `<form>`
   * submit, or the app calling `window.oxyReplay.formDone()`. False means `submitted`
   * of zero is "cannot tell", not "nobody finished". Absent from a server that does not
   * send it, which is read as a signal, as before.
   */
  submitSignal?: boolean;
}

/** How one field of a form was used. */
export interface FormField {
  field: string;
  /** Sessions that focused it. */
  sessions: number;
  /** Median time in it per session. */
  medianMs: number;
  /** Sessions that left it empty the last time they left it. */
  leftBlank: number;
  /** Sessions that came back to it. */
  refilled: number;
  /** Sessions that never submitted, and left the form from this field. */
  dropOffs: number;
  /** Median time from a session's first field to this one: the form's order. */
  reachedMs: number;
}

const formsPath = (orgSlug: string, appSlug: string) => `${appSlugPath(orgSlug, appSlug)}/forms`;

export const AppFormsService = {
  async forms(
    orgSlug: string,
    appSlug: string,
    query: { hours: number; environment: string }
  ): Promise<FormSummary[]> {
    const response = await apiClient.get<{ forms: FormSummary[] }>(formsPath(orgSlug, appSlug), {
      params: { hours: query.hours, ...environmentParams(query.environment) }
    });
    return response.data.forms;
  },

  async fields(
    orgSlug: string,
    appSlug: string,
    query: { hours: number; environment: string; path: string; form: string }
  ): Promise<FormField[]> {
    const response = await apiClient.get<{ fields: FormField[] }>(
      `${formsPath(orgSlug, appSlug)}/fields`,
      {
        params: {
          hours: query.hours,
          path: query.path,
          form: query.form,
          ...environmentParams(query.environment)
        }
      }
    );
    return response.data.fields;
  }
};

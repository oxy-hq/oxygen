// Session insights an app declares in `oxy-app.json` (the app-level
// `insights` block): replay, masking, the screens' query parameters, and the
// in-app surveys. Part of the manifest contract `manifest-types.ts` states and
// the JSON Schema is generated from (`scripts/gen-manifest-schema.mjs`), kept
// in its own file as `widgets.ts` is.

/** Session insights — the `insights` block in `oxy-app.json`. */
export interface OxyAppInsightsManifest {
  /** Record sessions for replay. Default: `false`. */
  replay?: boolean;
  /**
   * CSS selectors whose text is masked (replaced with `*`) in a recording — sales
   * figures, people's names. Up to 32; a selector the browser cannot parse is skipped.
   */
  mask?: string[];
  /**
   * CSS selectors whose elements are left out of a recording entirely (playback
   * shows an empty box of the same size) — an ID photo, a signature. Up to 32.
   */
  block?: string[];
  /**
   * Query parameters that are part of a screen, for an app that routes by one
   * (`["module"]` for `?module=tasks`). Heatmaps, forms, the recordings' screen
   * filter and survey triggers then treat `/?module=tasks` and `/?module=reports`
   * as two screens; every other query parameter is still dropped. Letters, digits,
   * `_ . -`; up to 5.
   */
  screenParams?: string[];
  /**
   * In-app surveys the platform shows and records (answers appear on the App
   * Console's Feedback page). Shown whatever `analytics` says. A survey that breaks
   * a rule is dropped at publish with a logged reason, never a failed publish.
   * Apps can also open one with `window.oxySurvey.show(id)`, and the SDK shell
   * offers the one marked `menu` as "Send feedback".
   */
  surveys?: OxyAppSurvey[];
}

/** One in-app survey — an entry of `insights.surveys`. Up to 10 per app. */
export interface OxyAppSurvey {
  /** Letters, digits, `-` or `_`; up to 64. */
  id: string;
  /** Accessible name of the survey card. */
  title?: string;
  /** Shown after the last answer. Default "Thank you!". */
  thanks?: string;
  /**
   * Show on a screen (a path prefix such as `/checklists`, or `/?module=tasks` with
   * `screenParams`) after a delay (≤ 3600 s) on that screen.
   */
  trigger?: { screen?: string; delaySeconds?: number };
  /** Once per person (remembered in their browser). Default `true`. */
  once?: boolean;
  /** Share of visits shown the survey, 0–1. Default `1`. */
  sample?: number;
  /**
   * Offer it from the SDK shell's rail and phone menu as "Send feedback" (or its
   * `title`), opened every time it is asked for (`once` and `sample` govern only
   * its `trigger`). One survey per app; a second `menu` is ignored. Default `false`.
   */
  menu?: boolean;
  /** 1 to 8 questions, asked one at a time. */
  questions: OxyAppSurveyQuestion[];
}

export interface OxyAppSurveyQuestion {
  id: string;
  /** `nps` 0–10, `stars` 1–5, `thumbs` 1/0, `choice` (2–8 `options`), `text` (≤ 1000 chars). */
  type: "nps" | "stars" | "thumbs" | "choice" | "text";
  /** Up to 200 characters. */
  prompt: string;
  options?: string[];
  /** Ask only when an earlier scale answer is within bounds. */
  showIf?: { question: string; atMost?: number; atLeast?: number };
}

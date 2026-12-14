// Runtime app-config injected into the browser by oxy when it serves
// a custom-app bundle's HTML. Lets a single bundle serve any
// registered app without having `(orgId, projectId)` baked in at
// build time — the serving layer injects it into the page on the way out.

/**
 * Shape of `window.__OXY_APP__` written by oxy at serve time.
 * Consumed by `loadCustomAppManifest` as the authoritative identity
 * source (overrides any hints in `oxy-app.json`).
 */
export interface OxyInjectedAppConfig {
  appId: string;
  slug: string;
  orgId: string;
  orgSlug: string;
  projectId: string;
  branch: string;
  /** Empty string means same-origin (the default for v2). */
  apiBaseUrl: string;
  /**
   * The app environment serving this page. Decided by the server from the
   * host (`staging--<org>--<slug>.…` is staging), never by the bundle: a build
   * is byte-identical in every environment, so this is the only way an app can
   * tell staging from production — to pick a provider's sandbox, or to label
   * itself. Absent on a server older than app environments.
   */
  environment?: OxyAppEnvironment;
  /**
   * The build that served this page — the `app_builds` id the runtime's update
   * agent compares with `<base>__oxy/build`. Absent on an older server.
   */
  buildId?: string;
  /**
   * What the injected runtime does about a new build: `off`, `observe`,
   * `auto` or `prompt`. Set by the server from the platform default and the
   * build's `performance.autoUpdate`. Absent on an older server.
   */
  updates?: "off" | "observe" | "auto" | "prompt";
  /**
   * The serving build's `insights` block, as the platform's recorder and survey
   * widget read it: present only when the build declared one. With
   * `analytics: false` it carries `surveys` alone (no `replay`, `mask` or
   * `block`): surveys are the app asking, so they, and the shell's "Send
   * feedback" entry, still appear. Absent on an older server.
   */
  insights?: OxyInjectedInsights;
}

/** The part of `window.__OXY_APP__.insights` the SDK reads. */
export interface OxyInjectedInsights {
  replay?: boolean;
  surveys?: { id: string; title?: string; menu?: boolean }[];
}

/** The platform's survey widget (`<base>__oxy/survey.js`), present once it has
 *  loaded on a page whose build declares `insights.surveys`. */
export interface OxySurveyWidget {
  /** Show survey `id` unless this browser already answered it (`once`). */
  show(id: string): void;
  /** Show survey `id` now, every time: the person asked for it. */
  open?(id: string): void;
}

/** An app environment: production, staging, or one engineer's dev slot. */
export type OxyAppEnvironment = "production" | "staging" | `dev-${string}`;

declare global {
  interface Window {
    __OXY_APP__?: OxyInjectedAppConfig;
    oxySurvey?: OxySurveyWidget;
  }
}

/**
 * Read the runtime app-config oxy injected at serve time. Returns
 * `undefined` outside the browser or when the global isn't set
 * (`pnpm dev` against a non-oxy server, etc. — manifest hints are
 * the fallback).
 */
export function readInjectedAppConfig(): OxyInjectedAppConfig | undefined {
  if (typeof window === "undefined") return undefined;
  return window.__OXY_APP__;
}

/**
 * The app environment serving this page (`window.__OXY_APP__.environment`).
 * Read-only: the server sets it from the host. `undefined` when oxy did not
 * serve the page, or served it before app environments existed — callers that
 * need a default should choose it deliberately rather than assume production.
 */
export function readAppEnvironment(): OxyAppEnvironment | undefined {
  return readInjectedAppConfig()?.environment;
}

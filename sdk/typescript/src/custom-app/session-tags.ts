/**
 * Tag the person's recorded session, so the app's admins can narrow the
 * console's session list to it: a store, a role, a kiosk, a step reached.
 *
 * Read by the platform's session recorder (`<base>__oxy/replay.js`), which an
 * app loads only when its build turns `insights.replay` on. Without it this
 * does nothing that leaves the page. Tags set before the recorder has loaded
 * wait in `window.oxyReplay.pending` and are sent once it starts.
 *
 * Keys are letters, digits and `_ . : -`, at most 40 characters; values are
 * text, numbers or booleans, cut at 100 characters; a session keeps 20 tags at
 * most. Tags are shown to the app's admins beside the recording, so never put
 * anything in one that a recording masks.
 */
export type OxySessionTags = Record<string, string | number | boolean>;

/** `window.oxyReplay` once the recorder runs, or the queue before it does. */
export interface OxyReplayApi {
  tag?(tags: OxySessionTags): void;
  pending?: OxySessionTags;
}

declare global {
  interface Window {
    oxyReplay?: OxyReplayApi;
  }
}

export function tagSession(tags: OxySessionTags): void {
  if (typeof window === "undefined") return;
  const replay = window.oxyReplay;
  if (typeof replay?.tag === "function") {
    replay.tag(tags);
    return;
  }
  window.oxyReplay = { ...replay, pending: { ...replay?.pending, ...tags } };
}

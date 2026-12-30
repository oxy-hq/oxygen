// `@oxy-hq/sdk/sources` — ready-made pipeline sources: `restSource` for any
// paginated REST API, and `githubSource` / `slackSource` built on it. Each
// returns `{ resources }` to spread into `definePipelineSource` from
// `@oxy-hq/sdk/pipelines`. Pure TS, no React, and none of `process`, `window`,
// `Buffer`, `TextEncoder`, `URL` or timers: it runs in the function isolate,
// where HTTP goes through `ctx.fetch` and secrets come from `ctx.env`. Guarded by
// `index.test.ts`.

export type { GitHubResource, GitHubSourceConfig } from "./github";
export { GITHUB_RESOURCES, githubSource } from "./github";
export { RetryableSourceError, TRANSIENT_STATUSES } from "./http";
export { restSource } from "./rest";
export type { SlackResource, SlackSourceConfig } from "./slack";
export { SLACK_RESOURCES, slackSource, slackTs } from "./slack";
export type {
  RestAuth,
  RestCursor,
  RestErrorContext,
  RestIncremental,
  RestPagination,
  RestResource,
  RestSourceConfig,
  RestSourceHandlers
} from "./types";

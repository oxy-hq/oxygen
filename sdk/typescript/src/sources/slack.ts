// `slackSource`: a Slack workspace's channels, users and channel messages, as
// pipeline source handlers built on `restSource`.
//
// ```ts
// import { definePipelineSource } from "@oxy-hq/sdk/pipelines";
// import { slackSource } from "@oxy-hq/sdk/sources";
//
// export default definePipelineSource({
//   timeoutSeconds: 300,
//   ...slackSource({ tokenEnv: "SLACK_BOT_TOKEN", channels: ["C0123", "C0456"] }),
// });
// ```
//
// Resource names, endpoints, `limit=200`, the `types` filter and the
// `response_metadata.next_cursor` paging follow airway's `slack_source`. Where
// it differs: `messages` reads the channels you list (airway read every channel
// `conversations.list` returned), each message carries its `channel`, and
// `messages` is incremental: a run asks for what is newer than `oldest`, and
// the next run's `oldest` is this run's start less a minute (records at the
// boundary come twice; `ts` + `channel` is the key). Thread replies are not
// read, as in airway.

import { PipelineSourceError } from "../custom-app/pipeline-source";
import { RetryableSourceError } from "./http";
import { restSource } from "./rest";
import type { RestErrorContext, RestResource, RestSourceHandlers } from "./types";

export type SlackResource = "channels" | "users" | "messages";

export const SLACK_RESOURCES: readonly SlackResource[] = ["channels", "users", "messages"];

export interface SlackSourceConfig {
  /** The `ctx.env` key holding a bot token, `xoxb-…` (default `SLACK_BOT_TOKEN`). */
  tokenEnv?: string;
  /**
   * Channel ids whose history `messages` reads. Required when `messages` is
   * served. Add a channel at the end of the list: it is then read from
   * `oldest`, its whole history, on the next run. Inserting or removing one
   * elsewhere shifts which channels the stored watermark covers.
   */
  channels?: readonly string[];
  /** Which resources to serve (default all; `messages` only when `channels` is given). */
  resources?: readonly SlackResource[];
  /** `conversations.list` `types` (default `public_channel,private_channel`, airway's). */
  channelTypes?: string;
  /** The first run's `oldest` for `messages`, a Slack `ts` (default: all history). */
  oldest?: string;
}

/** Slack errors a retry cannot fix stop the run; `ratelimited` and server trouble are retried. */
const RETRYABLE_ERRORS = [
  "ratelimited",
  "internal_error",
  "fatal_error",
  "service_unavailable",
  "request_timeout"
];

/** Slack answers 200 with `{ ok: false, error }` (airway reads it the same way). */
function check({ status, body }: RestErrorContext): void {
  if (status !== 200 || typeof body !== "object" || body === null) return;
  const { ok, error } = body as { ok?: unknown; error?: unknown };
  if (ok !== false) return;
  const code = typeof error === "string" ? error : "unknown_error";
  if (RETRYABLE_ERRORS.includes(code)) {
    throw new RetryableSourceError(`Slack answered ${code}; the host retries with backoff`, status);
  }
  throw new PipelineSourceError(`Slack answered ${code}`, `slack_${code}`);
}

/** A Slack `ts` (seconds, six decimals) for epoch milliseconds. */
export function slackTs(ms: number): string {
  return (ms / 1000).toFixed(6);
}

const CURSOR_PAGING = {
  type: "token",
  path: "response_metadata.next_cursor",
  param: "cursor",
  sizeParam: "limit",
  size: 200
} as const;

function resourcesFor(config: SlackSourceConfig): Record<SlackResource, RestResource> {
  return {
    channels: {
      path: "/conversations.list",
      params: { types: config.channelTypes ?? "public_channel,private_channel" },
      records: "channels",
      paginate: CURSOR_PAGING
    },
    users: { path: "/users.list", records: "members", paginate: CURSOR_PAGING },
    messages: {
      path: "/conversations.history",
      params: { channel: "{partition}" },
      records: "messages",
      paginate: CURSOR_PAGING,
      partitions: { values: config.channels ?? [], key: "channel" },
      incremental: {
        field: "ts",
        param: "oldest",
        order: "desc",
        initial: config.oldest,
        fromClock: slackTs
      }
    }
  };
}

/** Pipeline source handlers for a Slack workspace (module docs). */
export function slackSource(config: SlackSourceConfig = {}): RestSourceHandlers {
  const hasChannels = (config.channels?.length ?? 0) > 0;
  const names = config.resources ?? SLACK_RESOURCES.filter((r) => r !== "messages" || hasChannels);
  const all = resourcesFor(config);
  const chosen: Record<string, RestResource> = {};
  for (const name of names) {
    if (!(name in all)) {
      throw new Error(
        `slackSource: unknown resource \`${name}\`; it serves ${SLACK_RESOURCES.join(", ")}`
      );
    }
    if (name === "messages" && !hasChannels) {
      throw new Error("slackSource: `messages` needs `channels`, the channel ids to read");
    }
    chosen[name] = all[name];
  }
  return restSource({
    baseUrl: "https://slack.com/api",
    auth: { env: config.tokenEnv ?? "SLACK_BOT_TOKEN" },
    check,
    resources: chosen
  });
}

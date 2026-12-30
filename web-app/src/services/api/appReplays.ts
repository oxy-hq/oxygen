import type { eventWithTime } from "rrweb";
import { apiClient } from "./axios";
import { environmentParams } from "./customApps";

/**
 * Session recordings of a custom app: the routes behind the console's Sessions page
 * (`crates/custom-apps/api-serve/src/replay`). The recorder in the app's browser
 * (`@rrweb/record`) sends chunks; these read them back. Field names are camelCase on
 * the wire and are kept as-is here.
 *
 * App-admin standing only: a 403 or 404 is the caller's reach, not a fault. A 501 is a
 * deployment with no observability store (ClickHouse), which has nowhere to keep them.
 */

/** One recorded session, summed over its chunks. */
export interface ReplaySummary {
  recordingId: string;
  sessionId: string;
  userId: string;
  /** Empty for a viewer with no mailbox (a frontline PIN worker). */
  userEmail: string;
  /**
   * The viewer's name on their account, which tells PIN workers apart. Empty when they
   * have none; absent from a server that does not send it.
   */
  userName?: string;
  environment: string;
  buildId: string;
  /** ISO 8601, UTC. */
  startedAt: string;
  endedAt: string;
  /** First event to last, time in a hidden tab included. */
  durationMs: number;
  /**
   * The time the app was on screen: `durationMs` less the time the page sat in a hidden
   * tab. Absent from a server that does not measure it.
   */
  activeMs?: number;
  chunks: number;
  bytes: number;
  events: number;
  clicks: number;
  rageClicks: number;
  errors: number;
  networkErrors: number;
  navigations: number;
  /** Clicks nothing on the page answered within a second. */
  deadClicks: number;
  /**
   * 0–100: how much the session is worth watching. Rage clicks weigh most, then
   * errors, failed requests and dead clicks; a ranking, not a measurement.
   */
  score: number;
  /** What the score is for, in a few words ("3 rage clicks"). Empty for a smooth session. */
  reason: string;
  /** The screens seen, in order, with the app's base path stripped (`/checklists`). */
  paths: string[];
  userAgent: string;
  viewportWidth: number;
  /** The address the page connected from; empty when none was recorded. */
  ip?: string;
  /** What the app tagged the session with (`tagSession`), each `key=value`. */
  tags?: string[];
}

export interface ReplayList {
  /** Newest first. */
  replays: ReplaySummary[];
}

/** One recording, whole: every rrweb event in order, ready for `new Replayer(events)`. */
export interface ReplayRecording {
  replay: ReplaySummary;
  events: eventWithTime[];
  /** Chunks the summary counts that could not be read: playback jumps across them. */
  missingChunks: number;
  /** The recording was longer than the server will return in one read. */
  truncated: boolean;
  /** The newest chunk's sequence number: what a live view asks for chunks after. */
  lastSeq?: number | null;
}

/** Someone in the app now: a page on screen whose last chunk arrived in the last
 *  fifteen minutes; idle when none came in the last minute. */
export interface LiveViewer {
  recordingId: string;
  userId: string;
  userEmail: string;
  /** Their account name, so a frontline worker with no email can be told apart; empty
   *  when the account has none. Absent from a server older than it. */
  userName?: string;
  startedAt: string;
  lastSeenAt: string;
  /** The screen they are on, base path stripped. */
  currentPath: string;
  viewportWidth: number;
  /** `null` while they are active; otherwise seconds since their page last sent part
   *  of their session (it sends nothing while nothing changes). Absent from a server
   *  older than it, which lists active people only. */
  idleSeconds?: number | null;
}

/** What a session list is narrowed to; an empty value is no filter. */
export interface ReplayFilters {
  userId: string;
  /** A screen the recording reached. */
  path: string;
  /** `phone`, `tablet` or `desk`. */
  device: string;
  /** A build row id. */
  buildId: string;
  /** `key=value`. */
  tag: string;
}

export const NO_REPLAY_FILTERS: ReplayFilters = {
  userId: "",
  path: "",
  device: "",
  buildId: "",
  tag: ""
};

export interface ReplayListQuery {
  /** 1..720. */
  hours: number;
  /** 1..200. */
  limit: number;
  environment: string;
  filters?: ReplayFilters;
  /**
   * Only sessions with a rage click, an error, a failed request or a dead click. The
   * server narrows before it caps the list, so an older one is not lost behind the
   * newest `limit`.
   */
  problems?: boolean;
}

/** One value a list can be narrowed to, with how many recordings have it. */
export interface ReplayFacet {
  value: string;
  /** A person's email for a user id, else their name, else empty; otherwise the value. */
  label: string;
  sessions: number;
}

export interface ReplayFacets {
  people: ReplayFacet[];
  screens: ReplayFacet[];
  devices: ReplayFacet[];
  versions: ReplayFacet[];
  tags: ReplayFacet[];
}

/**
 * What a privacy delete did. `pending` when the recordings are gone but their index is
 * still being cleared, which finishes in the background; `note` says so in the server's
 * words.
 */
export interface ReplayDeletion {
  deletedChunks: number;
  pending?: boolean;
  note?: string;
}

/** The list's filters as the route's query parameters, the empty ones left out. */
const filterParams = (f: ReplayFilters = NO_REPLAY_FILTERS) =>
  Object.fromEntries(
    [
      ["user_id", f.userId],
      ["path", f.path],
      ["device", f.device],
      ["build_id", f.buildId],
      ["tag", f.tag]
    ].filter(([, v]) => v)
  );

/** An app's slug-addressed root, which the insight routes (replays, heatmaps, AI notes) share. */
export const appSlugPath = (orgSlug: string, appSlug: string) =>
  `/customer-apps/${encodeURIComponent(orgSlug)}/${encodeURIComponent(appSlug)}`;

const replaysPath = (orgSlug: string, appSlug: string) =>
  `${appSlugPath(orgSlug, appSlug)}/replays`;

export const AppReplaysService = {
  /** What the list over the last `hours` can be narrowed to. */
  async facets(
    orgSlug: string,
    appSlug: string,
    query: { hours: number; environment: string }
  ): Promise<ReplayFacets> {
    const response = await apiClient.get<ReplayFacets>(`${replaysPath(orgSlug, appSlug)}/facets`, {
      params: { hours: query.hours, ...environmentParams(query.environment) }
    });
    return response.data;
  },
  /** Recorded sessions in one environment over the last `hours`, newest first. */
  async list(orgSlug: string, appSlug: string, query: ReplayListQuery): Promise<ReplayList> {
    const response = await apiClient.get<ReplayList>(replaysPath(orgSlug, appSlug), {
      params: {
        hours: query.hours,
        limit: query.limit,
        ...environmentParams(query.environment),
        ...filterParams(query.filters),
        ...(query.problems ? { problems: 1 } : {})
      }
    });
    return response.data;
  },

  /**
   * One recording's events. 404 when it does not exist (or no longer does). A live
   * view reads it as a cursor (`live`): every read, its first included, returns an
   * unbroken run and stops at a chunk not there yet, so `lastSeq` never passes one;
   * with `sinceSeq`, only the chunks after that one.
   */
  async get(
    orgSlug: string,
    appSlug: string,
    recordingId: string,
    environment: string,
    { sinceSeq, live }: { sinceSeq?: number | null; live?: boolean } = {}
  ): Promise<ReplayRecording> {
    const response = await apiClient.get<ReplayRecording>(
      `${replaysPath(orgSlug, appSlug)}/${encodeURIComponent(recordingId)}`,
      {
        params: {
          ...environmentParams(environment),
          ...(sinceSeq != null ? { since_seq: sinceSeq } : {}),
          ...(live ? { live: true } : {})
        }
      }
    );
    return response.data;
  },

  /** Who is in the app now, in one environment. */
  async live(orgSlug: string, appSlug: string, environment: string): Promise<LiveViewer[]> {
    const response = await apiClient.get<{ live: LiveViewer[] }>(
      `${replaysPath(orgSlug, appSlug)}/live`,
      { params: environmentParams(environment) }
    );
    return response.data.live;
  },

  /**
   * Every recording of one viewer in this app, in every environment: a privacy request.
   * 200 when all is done; 202 (`pending`) when the recordings are gone and their index
   * is still being cleared.
   */
  async deleteForUser(orgSlug: string, appSlug: string, userId: string): Promise<ReplayDeletion> {
    const response = await apiClient.delete<ReplayDeletion>(replaysPath(orgSlug, appSlug), {
      params: { user_id: userId }
    });
    return response.data;
  }
};

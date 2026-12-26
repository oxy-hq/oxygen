// Rooms: people who have this app open see each other and send each other
// small messages, over a WebSocket the platform holds.
//
// One connection per room per page, shared by everything that joins it. It
// comes back by itself: every deploy ends connections, and the platform ends
// each one after 15 minutes so access is asked again. After a reconnect the
// member list starts over and this page's last state is said again.
//
// Nothing in a room is stored. A fact or a record is written by a function.

import { Pace, PER_SECOND, Pings } from "./room-gauges";
import { RoomLink } from "./room-link";

/** The rooms' path under the app's root, before the room's name. */
export const ROOMS_PATH = "__oxy/rooms/";
/** The most bytes one message or state may be as JSON. */
export const ROOM_MAX_DATA_BYTES = 1024;

/** One connection in a room. A person with two tabs is two members of one `user`. */
export interface RoomMember<S = unknown> {
  id: string;
  /** The person's id, from their session. */
  user: string;
  /** The person's name, from their session. */
  name: string;
  /** The last state they set. What you set yourself is not told back to you. */
  state?: S;
}

/**
 * - `connecting`: not in the room yet
 * - `open`: in the room
 * - `reconnecting`: was in the room, and is on the way back
 * - `unavailable`: this app has no rooms here (they are off for the
 *   organization, or this is `pnpm dev`)
 * - `refused`: the platform ended it for breaking a rule; it does not come back
 * - `closed`: left
 */
export type RoomStatus =
  "connecting" | "open" | "reconnecting" | "unavailable" | "refused" | "closed";

export interface RoomSnapshot<S = unknown> {
  status: RoomStatus;
  /** Which member this page is; null while not in the room. */
  you: string | null;
  /** Everyone here, this page included. Empty while not in the room. */
  members: RoomMember<S>[];
  /** Milliseconds to the platform and back, lately; null until measured. */
  ping: number | null;
}

export interface RoomHandlers<S = unknown, M = unknown> {
  /** Somebody else sent a message. */
  onMessage?(data: M, from: RoomMember<S>): void;
  /** Somebody else set their state. */
  onState?(state: S, from: RoomMember<S>): void;
  /** Anything in the snapshot changed. */
  onChange?(snapshot: RoomSnapshot<S>): void;
}

export interface Room<S = unknown, M = unknown> {
  snapshot(): RoomSnapshot<S>;
  /**
   * Tell everyone else here. Not kept: who joins later never sees it. False
   * when it was not sent (not in the room, too many a second, or a network
   * that is not keeping up).
   */
  send(data: M): boolean;
  /**
   * What is true of you now. Only the newest matters: calls that come too
   * fast are folded into the last, it is said again after a reconnect, and
   * who joins later is told it. A page is one member: two users of one room
   * on a page share one state.
   */
  setState(state: S): void;
  leave(): void;
}

const PING_EVERY_MS = 5000;
/** A snapshot of nobody, from outside the room. */
const NOT_IN_ROOM = { you: null, members: [], ping: null };

type Frame =
  | { t: "open"; you: string; members: RoomMember[] }
  | { t: "join"; member: RoomMember }
  | { t: "leave"; id: string }
  | { t: "msg" | "state"; from: string; d: unknown }
  | { t: "pong"; n: number };

/** `data` as it is sent. Throws a `RangeError` when it is too large. */
export function encodeRoomData(data: unknown): string {
  const text = JSON.stringify(data === undefined ? null : data) ?? "null";
  const size = new TextEncoder().encode(text).length;
  if (size > ROOM_MAX_DATA_BYTES)
    throw new RangeError(`a room message is ${size} bytes; the most is ${ROOM_MAX_DATA_BYTES}`);
  return text;
}

/** Who is here after `frame`. */
function membersAfter(members: RoomMember[], frame: Frame): RoomMember[] {
  switch (frame.t) {
    case "open":
      return frame.members;
    case "join":
      return [...members.filter((m) => m.id !== frame.member.id), frame.member];
    case "leave":
      return members.filter((m) => m.id !== frame.id);
    case "state":
      return members.map((m) => (m.id === frame.from ? { ...m, state: frame.d } : m));
    default:
      return members;
  }
}

function readFrame(text: string): Frame | null {
  try {
    return JSON.parse(text) as Frame;
  } catch {
    return null;
  }
}

/** One room on this page, and everything here that uses it. */
class Connection {
  private readonly users = new Set<RoomHandlers>();
  private readonly link: RoomLink;
  private snap: RoomSnapshot = { ...NOT_IN_ROOM, status: "connecting" };
  private pace = new Pace();
  private pings = new Pings();
  private beat: ReturnType<typeof setInterval> | null = null;
  private later: ReturnType<typeof setTimeout> | null = null;
  private state: string | null = null;
  private unsaid = false;

  constructor(
    url: string,
    private readonly gone: () => void
  ) {
    this.link = new RoomLink(url, {
      onText: (text) => this.hear(readFrame(text)),
      onDown: (status) => this.down(status)
    });
    this.link.connect();
  }

  snapshot(): RoomSnapshot {
    return this.snap;
  }

  add(user: RoomHandlers): void {
    this.users.add(user);
  }

  remove(user: RoomHandlers): void {
    this.users.delete(user);
    // A short grace: an effect that re-runs leaves and joins at once.
    setTimeout(() => {
      if (this.users.size > 0 || this.snap.status === "closed") return;
      this.link.close();
      this.gone();
      this.down("closed");
    }, 0);
  }

  send(data: unknown): boolean {
    const text = encodeRoomData(data);
    return this.snap.status === "open" && this.say(`{"t":"msg","d":${text}}`);
  }

  setState(state: unknown): void {
    this.state = encodeRoomData(state);
    this.unsaid = true;
    this.sayState();
  }

  private readonly say = (text: string): boolean =>
    !this.link.backedUp && this.pace.allows() && this.link.write(text);

  /** A ping goes out even when backed up: it is how a dead connection is noticed. */
  private readonly ping = (text: string): boolean => this.link.write(text);

  private sayState(): void {
    if (!this.unsaid || this.later || this.snap.status !== "open") return;
    this.unsaid = !this.say(`{"t":"state","d":${this.state}}`);
    if (!this.unsaid) return;
    this.later = setTimeout(() => {
      this.later = null;
      this.sayState();
    }, 1000 / PER_SECOND);
  }

  private change(next: Partial<RoomSnapshot>): void {
    this.snap = { ...this.snap, ...next };
    for (const user of [...this.users]) user.onChange?.(this.snap);
  }

  private hear(frame: Frame | null): void {
    if (frame?.t === "pong") {
      const ping = this.pings.answer(frame.n);
      if (ping !== null) this.change({ ping });
    } else if (frame?.t === "open") {
      this.opened(frame);
    } else if (frame) {
      const members = membersAfter(this.snap.members, frame);
      if (members !== this.snap.members) this.change({ members });
      if (frame.t === "msg" || frame.t === "state") this.tell(frame);
    }
  }

  /** What one member said, to everything on the page that listens. */
  private tell(frame: Frame & { t: "msg" | "state" }): void {
    const from = this.snap.members.find((m) => m.id === frame.from);
    if (!from) return;
    for (const user of [...this.users]) {
      if (frame.t === "msg") user.onMessage?.(frame.d, from);
      else user.onState?.(frame.d, from);
    }
  }

  private opened(frame: Frame & { t: "open" }): void {
    this.link.up();
    this.pace = new Pace();
    this.pings = new Pings();
    this.unsaid = this.state !== null;
    this.change({ status: "open", you: frame.you, members: frame.members, ping: null });
    this.sayState();
    this.pings.ask(this.ping);
    this.beat = setInterval(() => {
      if (this.pings.unanswered) this.link.lost(0);
      else this.pings.ask(this.ping);
    }, PING_EVERY_MS);
  }

  private down(status: RoomStatus): void {
    if (this.beat) clearInterval(this.beat);
    if (this.later) clearTimeout(this.later);
    this.beat = this.later = null;
    this.change({ ...NOT_IN_ROOM, status });
  }
}

const connections = new Map<string, Connection>();

/** Join the room at `url` (`<app>/__oxy/rooms/<room>`), sharing the page's connection to it. */
export function joinRoomAt<S = unknown, M = unknown>(
  url: string,
  handlers: RoomHandlers<S, M> = {}
): Room<S, M> {
  let connection = connections.get(url);
  if (!connection) {
    connection = new Connection(url, () => connections.delete(url));
    connections.set(url, connection);
  }
  const mine = connection;
  // A copy, so one object passed twice is two users.
  const user = { ...handlers } as RoomHandlers;
  mine.add(user);
  let here = true;
  return {
    snapshot: () => mine.snapshot() as RoomSnapshot<S>,
    send: (data) => here && mine.send(data),
    setState: (state) => {
      if (here) mine.setState(state);
    },
    leave: () => {
      if (!here) return;
      here = false;
      mine.remove(user);
    }
  };
}

// The socket under a room: opened, and opened again whenever it ends for a
// reason that coming back can mend. What is said on it is `rooms.ts`'s.

/** Where the link stands; see `RoomStatus` in `rooms.ts`. */
export type LinkDown = "connecting" | "reconnecting" | "unavailable" | "refused";

const BACKOFF_FIRST_MS = 500;
const BACKOFF_MAX_MS = 30_000;
/** A connection this old was a good one: the next wait starts small again. */
const SETTLED_MS = 5000;
const OPEN_WITHIN_MS = 15_000;
/** Close codes for a broken rule: policy, and too large. */
const RULE_CODES = new Set([1008, 1009]);
/**
 * The platform's reason for a 1008 that is not the app's doing: `Pace` keeps under the limit,
 * but a network that stalls hands over everything it held at once. Coming back mends that.
 */
const TOO_FAST = "too many messages";
/** More than this still waiting to leave the browser: the network is not taking it. */
const BACKED_UP_BYTES = 16 * 1024;

function socketUrl(url: string): string {
  const full = new URL(url, window.location.href);
  full.protocol = full.protocol === "http:" ? "ws:" : "wss:";
  return full.href;
}

export interface LinkEvents {
  onText(text: string): void;
  /** The link is not up, or no longer. */
  onDown(status: LinkDown): void;
}

export class RoomLink {
  private socket: WebSocket | null = null;
  private retry: ReturnType<typeof setTimeout> | null = null;
  private slow: ReturnType<typeof setTimeout> | null = null;
  private attempt = 0;
  private upSince: number | null = null;
  private wasUp = false;

  constructor(
    private readonly url: string,
    private readonly events: LinkEvents
  ) {
    window.addEventListener("online", this.hurry);
    document.addEventListener("visibilitychange", this.hurry);
  }

  connect(): void {
    let socket: WebSocket;
    try {
      socket = new WebSocket(socketUrl(this.url));
    } catch {
      this.events.onDown("unavailable");
      return;
    }
    this.socket = socket;
    this.slow = setTimeout(() => this.lost(0), OPEN_WITHIN_MS);
    socket.onmessage = (event) => {
      if (this.socket === socket) this.events.onText(String(event.data));
    };
    socket.onclose = (event) => {
      if (this.socket === socket) this.lost(event.code, event.reason);
    };
  }

  /** The platform let us in: a socket alone does not say so. */
  up(): void {
    if (this.slow) clearTimeout(this.slow);
    this.slow = null;
    this.upSince = performance.now();
    this.wasUp = true;
  }

  /** Saying more now would only pile up, to arrive all at once. */
  get backedUp(): boolean {
    return (this.socket?.bufferedAmount ?? 0) > BACKED_UP_BYTES;
  }

  write(text: string): boolean {
    if (this.socket?.readyState !== 1) return false;
    this.socket.send(text);
    return true;
  }

  /** It ended with `code`, or (0) we gave up on it. */
  lost(code: number, reason = ""): void {
    const since = this.upSince;
    this.drop();
    if (since !== null && RULE_CODES.has(code) && reason !== TOO_FAST) {
      this.events.onDown("refused");
      return;
    }
    if (since !== null && performance.now() - since >= SETTLED_MS) this.attempt = 0;
    this.events.onDown(this.wasUp ? "reconnecting" : "connecting");
    this.wait();
    if (since === null) void this.probe();
  }

  close(): void {
    this.drop();
    window.removeEventListener("online", this.hurry);
    document.removeEventListener("visibilitychange", this.hurry);
  }

  /** A browser is not told why a socket failed to open, so ask with a plain request. */
  private async probe(): Promise<void> {
    const waiting = this.retry;
    try {
      const resp = await fetch(this.url, { credentials: "include", redirect: "manual" });
      // 404: off for this organization. A page (2xx) is a server without rooms, as
      // `pnpm dev` is. Rooms answer a plain request 426, and a lost session redirects.
      if ((resp.status !== 404 && !resp.ok) || !waiting || this.retry !== waiting) return;
      clearTimeout(waiting);
      this.retry = null;
      this.events.onDown("unavailable");
    } catch {
      // Offline: the wait already set tries again.
    }
  }

  /** Come back after a random wait, so a deploy does not bring everyone back at once. */
  private wait(): void {
    const most = Math.min(BACKOFF_MAX_MS, BACKOFF_FIRST_MS * 2 ** this.attempt);
    this.attempt += 1;
    this.retry = setTimeout(
      () => {
        this.retry = null;
        this.connect();
      },
      most * (0.2 + Math.random() * 0.8)
    );
  }

  /** Back online, or looked at again: do not sit out a long wait. */
  private readonly hurry = (): void => {
    if (!this.retry || document.visibilityState === "hidden") return;
    clearTimeout(this.retry);
    this.attempt = 0;
    this.wait();
  };

  private drop(): void {
    const { socket } = this;
    this.socket = null;
    this.upSince = null;
    if (this.retry) clearTimeout(this.retry);
    if (this.slow) clearTimeout(this.slow);
    this.retry = this.slow = null;
    socket?.close();
  }
}

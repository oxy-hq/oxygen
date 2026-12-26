// `useRoom` and `joinRoom`: a room of the app this page is, by its name.
//
// ```tsx
// const room = useRoom<{ editing: string }>("order:42");
// room.setState({ editing: "notes" });
// room.members.map((m) => `${m.name}: ${m.state?.editing}`);
// ```

import * as React from "react";
import { readInjectedAppConfig } from "./inject";
import { useOxyApp } from "./react";
import {
  encodeRoomData,
  joinRoomAt,
  ROOMS_PATH,
  type Room,
  type RoomHandlers,
  type RoomSnapshot
} from "./rooms";

const NOT_IN: RoomSnapshot = { status: "connecting", you: null, members: [], ping: null };

function roomUrl(org: string | undefined | null, app: string | undefined | null, room: string) {
  if (!org || !app) return null;
  const root = `/customer-apps/${encodeURIComponent(org)}/${encodeURIComponent(app)}`;
  return `${root}/${ROOMS_PATH}${encodeURIComponent(room)}`;
}

/**
 * Join a room without React: for a game or a canvas that draws many times a
 * second. `null` when the page is not served as an app (`pnpm dev`).
 */
export function joinRoom<S = unknown, M = unknown>(
  room: string,
  handlers?: RoomHandlers<S, M>
): Room<S, M> | null {
  const app = readInjectedAppConfig();
  const url = app?.appId ? roomUrl(app.orgSlug, app.slug, room) : null;
  return url ? joinRoomAt<S, M>(url, handlers) : null;
}

export interface UseRoomOptions<S, M> extends Pick<RoomHandlers<S, M>, "onMessage"> {
  /** Stay out of the room while false. */
  enabled?: boolean;
}

export type UseRoomResult<S, M> = RoomSnapshot<S> & Pick<Room<S, M>, "send" | "setState">;

/** Be in a room while mounted. Renders whenever somebody joins, leaves or sets their state. */
export function useRoom<S = unknown, M = unknown>(
  name: string,
  { enabled = true, onMessage }: UseRoomOptions<S, M> = {}
): UseRoomResult<S, M> {
  const { orgSlug, appSlug } = useOxyApp();
  const url = enabled ? roomUrl(orgSlug, appSlug, name) : null;
  const [snapshot, setSnapshot] = React.useState(NOT_IN as RoomSnapshot<S>);
  const room = React.useRef<Room<S, M> | null>(null);
  const heard = React.useRef(onMessage);
  // A state set before the room is joined is said on joining. A new room
  // starts without the last one's.
  const wanted = React.useRef<{ state: S } | null>(null);
  React.useEffect(() => {
    heard.current = onMessage;
  });

  React.useEffect(() => {
    if (!url) return;
    const joined = joinRoomAt<S, M>(url, {
      onChange: setSnapshot,
      onMessage: (data, from) => heard.current?.(data, from)
    });
    room.current = joined;
    if (wanted.current) joined.setState(wanted.current.state);
    setSnapshot(joined.snapshot());
    return () => {
      room.current = null;
      wanted.current = null;
      joined.leave();
      setSnapshot(NOT_IN as RoomSnapshot<S>);
    };
  }, [url]);

  const send = React.useCallback((data: M) => room.current?.send(data) ?? false, []);
  const setState = React.useCallback((state: S) => {
    // Too large throws here, at the caller, joined or not: never later, on joining.
    encodeRoomData(state);
    wanted.current = { state };
    room.current?.setState(state);
  }, []);
  return { ...snapshot, send, setState };
}

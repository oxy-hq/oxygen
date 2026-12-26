// @vitest-environment jsdom
import * as React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mount, type Page, servePage, setHidden, settle } from "./notifications.harness";
import { joinRoomAt, type Room, type RoomHandlers } from "./rooms";
import { joinRoom, type UseRoomResult, useRoom } from "./use-room";

const URL_A = "/customer-apps/o/a/__oxy/rooms/lobby";
const ME = { id: "me", user: "u1", name: "Ann" };
const BO = { id: "bo", user: "u2", name: "Bo" };

class FakeSocket {
  static all: FakeSocket[] = [];
  static get last() {
    return FakeSocket.all[FakeSocket.all.length - 1];
  }
  readyState = 0;
  bufferedAmount = 0;
  sent: Array<{ t: string; d?: unknown; n?: number }> = [];
  onmessage: ((e: { data: string }) => void) | null = null;
  onclose: ((e: { code: number; reason: string }) => void) | null = null;
  constructor(public url: string) {
    FakeSocket.all.push(this);
  }
  send(text: string) {
    this.sent.push(JSON.parse(text));
  }
  close() {
    this.readyState = 3;
  }
  hear(frame: unknown) {
    this.onmessage?.({ data: JSON.stringify(frame) });
  }
  open(members: unknown[] = [ME]) {
    this.readyState = 1;
    this.hear({ t: "open", you: "me", members });
  }
  end(code: number, reason = "") {
    this.readyState = 3;
    this.onclose?.({ code, reason });
  }
  said(t: string) {
    return this.sent.filter((f) => f.t === t);
  }
  /** Answer the newest ping. */
  pong() {
    const pings = this.said("ping");
    this.hear({ t: "pong", n: pings[pings.length - 1].n });
  }
}

let probe = 426;
let joined: Room[] = [];
let page: Page | null = null;
const join = (handlers?: RoomHandlers) => {
  const room = joinRoomAt(URL_A, handlers);
  joined.push(room);
  return room;
};

beforeEach(() => {
  vi.useFakeTimers();
  FakeSocket.all = [];
  probe = 426;
  joined = [];
  vi.stubGlobal("WebSocket", FakeSocket);
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => new Response(null, { status: probe }))
  );
});
afterEach(async () => {
  await page?.unmount();
  page = null;
  for (const room of joined) room.leave();
  vi.advanceTimersByTime(1);
  setHidden(false);
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("being in a room", () => {
  it("is one connection for the page, and ends when the last user leaves", () => {
    const a = join();
    const b = join();
    expect(FakeSocket.all).toHaveLength(1);
    expect(FakeSocket.last.url).toBe(`ws://${window.location.host}${URL_A}`);
    a.leave();
    a.leave();
    vi.advanceTimersByTime(1);
    expect(FakeSocket.last.readyState).toBe(0);
    b.leave();
    vi.advanceTimersByTime(1);
    expect(FakeSocket.last.readyState).toBe(3);
    expect(b.snapshot().status).toBe("closed");
    expect(b.send(1)).toBe(false);
  });

  it("follows who is here, what they say and what is true of them", () => {
    const onMessage = vi.fn();
    const onState = vi.fn();
    const room = join({ onMessage, onState });
    const s = FakeSocket.last;
    s.open();
    s.hear({ t: "join", member: BO });
    s.hear({ t: "join", member: BO }); // told twice changes nothing
    s.hear({ t: "state", from: "bo", d: { x: 1 } });
    s.hear({ t: "msg", from: "bo", d: "hi" });
    s.hear({ t: "something-newer" });
    expect(room.snapshot()).toMatchObject({
      status: "open",
      you: "me",
      members: [ME, { ...BO, state: { x: 1 } }]
    });
    expect(onState).toHaveBeenCalledWith({ x: 1 }, expect.objectContaining({ id: "bo" }));
    expect(onMessage).toHaveBeenCalledWith("hi", expect.objectContaining({ name: "Bo" }));
    s.hear({ t: "leave", id: "bo" });
    expect(room.snapshot().members).toEqual([ME]);
  });
});

describe("coming back", () => {
  it("reconnects after a deploy, and says its last state again", () => {
    const room = join();
    room.setState({ x: 1 });
    FakeSocket.last.open();
    room.setState({ x: 2 });
    expect(FakeSocket.last.said("state").map((f) => f.d)).toEqual([{ x: 1 }, { x: 2 }]);
    FakeSocket.last.end(1001);
    expect(room.snapshot()).toMatchObject({ status: "reconnecting", you: null, members: [] });
    expect(room.send("lost")).toBe(false);
    vi.advanceTimersByTime(500);
    expect(FakeSocket.all).toHaveLength(2);
    FakeSocket.last.open();
    expect(room.snapshot().status).toBe("open");
    expect(FakeSocket.last.said("state").map((f) => f.d)).toEqual([{ x: 2 }]);
  });

  it("waits a random time, longer after each failure", async () => {
    const random = vi.spyOn(Math, "random").mockReturnValue(1);
    join();
    const waits: number[] = [];
    for (let i = 0; i < 4; i++) {
      const before = FakeSocket.all.length;
      FakeSocket.last.end(1006);
      let ms = 0;
      while (FakeSocket.all.length === before && ms < 60_000) {
        await vi.advanceTimersByTimeAsync(100);
        ms += 100;
      }
      waits.push(ms);
    }
    expect(waits).toEqual([500, 1000, 2000, 4000]);
    random.mockReturnValue(0);
    FakeSocket.last.end(1006);
    await vi.advanceTimersByTimeAsync(1600);
    expect(FakeSocket.all).toHaveLength(6);
    random.mockRestore();
  });

  it("does not sit out a long wait once the page is looked at again", async () => {
    join();
    for (let i = 0; i < 6; i++) {
      FakeSocket.last.end(1006);
      await vi.advanceTimersByTimeAsync(30_000);
    }
    FakeSocket.last.end(1006);
    const before = FakeSocket.all.length;
    window.dispatchEvent(new Event("online"));
    await vi.advanceTimersByTimeAsync(500);
    expect(FakeSocket.all.length).toBe(before + 1);
  });

  it.each([1008, 1009])("does not come back after breaking a rule (%i)", (code) => {
    const room = join();
    FakeSocket.last.open();
    FakeSocket.last.end(code);
    vi.advanceTimersByTime(120_000);
    expect(room.snapshot().status).toBe("refused");
    expect(FakeSocket.all).toHaveLength(1);
  });

  it("comes back when a stalled network made it look too fast", () => {
    const room = join();
    room.setState({ x: 1 });
    FakeSocket.last.open();
    FakeSocket.last.end(1008, "too many messages");
    expect(room.snapshot().status).toBe("reconnecting");
    vi.advanceTimersByTime(500);
    FakeSocket.last.open();
    expect(room.snapshot().status).toBe("open");
    expect(FakeSocket.last.said("state").map((f) => f.d)).toEqual([{ x: 1 }]);
  });

  it.each([404, 200])("stops where there are no rooms (%i)", async (status) => {
    probe = status;
    const room = join();
    FakeSocket.last.end(1006);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(room.snapshot().status).toBe("unavailable");
    expect(FakeSocket.all).toHaveLength(1);
  });

  it("gives up on a socket that never opens", async () => {
    join();
    await vi.advanceTimersByTimeAsync(15_000 + 500);
    expect(FakeSocket.all).toHaveLength(2);
  });
});

describe("ping", () => {
  it("is the middle of the last few", () => {
    const room = join();
    const s = FakeSocket.last;
    s.open();
    expect(room.snapshot().ping).toBeNull();
    for (const ms of [200, 900, 210]) {
      vi.advanceTimersByTime(ms);
      s.pong();
      s.hear({ t: "pong", n: 999 }); // not one we asked
      vi.advanceTimersByTime(5000 - ms);
    }
    expect(room.snapshot().ping).toBe(210);
  });

  it("notices a connection that died without saying so", () => {
    const room = join();
    FakeSocket.last.open();
    vi.advanceTimersByTime(10_000);
    expect(room.snapshot().status).toBe("reconnecting");
    vi.advanceTimersByTime(500);
    expect(FakeSocket.all).toHaveLength(2);
  });
});

describe("keeping within the platform's limits", () => {
  it("folds states that come too fast into the newest, and never goes past the pace", () => {
    const room = join();
    const s = FakeSocket.last;
    s.open();
    for (let ms = 0; ms < 5000; ms += 10) {
      room.setState(ms);
      vi.advanceTimersByTime(10);
    }
    vi.advanceTimersByTime(200);
    const states = s.said("state");
    expect(states[states.length - 1].d).toBe(4990);
    // 60 at once and 20 a second is where the platform hangs up.
    expect(s.sent.length).toBeLessThanOrEqual(60 + 5 * 20);
    expect(states.length).toBeGreaterThan(5 * 10);
  });

  it("does not pile up on a network that has stopped taking it", () => {
    const room = join();
    const s = FakeSocket.last;
    s.open();
    s.pong();
    s.bufferedAmount = 20_000;
    expect(room.send("late")).toBe(false);
    for (let x = 0; x < 50; x++) room.setState({ x });
    vi.advanceTimersByTime(1000);
    expect(s.said("state")).toHaveLength(0);
    s.bufferedAmount = 0;
    vi.advanceTimersByTime(100);
    expect(s.said("state").map((f) => f.d)).toEqual([{ x: 49 }]);
    // Still asked while backed up, so a dead connection is noticed.
    s.bufferedAmount = 20_000;
    vi.advanceTimersByTime(15_000);
    expect(room.snapshot().status).toBe("reconnecting");
  });

  it("says when a message was not sent", () => {
    const room = join();
    expect(room.send("early")).toBe(false);
    FakeSocket.last.open();
    const sent = Array.from({ length: 100 }, (_, i) => room.send(i)).filter(Boolean).length;
    expect(sent).toBe(FakeSocket.last.said("msg").length);
    expect(sent).toBeLessThan(60);
  });

  it("refuses what is too large, in bytes", () => {
    const room = join();
    FakeSocket.last.open();
    expect(() => room.send("é".repeat(600))).toThrow(RangeError);
    expect(room.send("x".repeat(1022))).toBe(true);
    expect(room.send(undefined)).toBe(true); // null, never a frame without data
    expect(FakeSocket.last.said("msg")[1]).toEqual({ t: "msg", d: null });
  });
});

describe("useRoom", () => {
  let seen: UseRoomResult<unknown, unknown>;
  function Probe({ room = "lobby", enabled = true }: { room?: string; enabled?: boolean }) {
    const joinedRoom = useRoom(room, { enabled });
    seen = joinedRoom;
    const { setState } = joinedRoom;
    React.useEffect(() => setState({ room }), [setState, room]);
    return null;
  }

  it("joins as mounted, tells its state, and leaves", async () => {
    servePage();
    page = await mount(
      <React.StrictMode>
        <Probe />
      </React.StrictMode>,
      fetch
    );
    await settle();
    expect(FakeSocket.all).toHaveLength(1);
    const s = FakeSocket.last;
    await React.act(async () => s.open());
    expect(seen.status).toBe("open");
    expect(s.said("state").map((f) => f.d)).toEqual([{ room: "lobby" }]);
    await React.act(async () => s.hear({ t: "join", member: BO }));
    expect(seen.members).toHaveLength(2);
    await page.unmount();
    page = null;
    await vi.advanceTimersByTimeAsync(1);
    expect(s.readyState).toBe(3);
  });

  it("stays out while not enabled", async () => {
    servePage();
    page = await mount(<Probe enabled={false} />, fetch);
    await settle();
    expect(FakeSocket.all).toHaveLength(0);
  });

  it("refuses a state that is too large at the call, joined or not", async () => {
    let enable = (_: boolean) => {};
    function Later() {
      const [enabled, setEnabled] = React.useState(false);
      enable = setEnabled;
      return <Probe enabled={enabled} />;
    }
    servePage();
    page = await mount(<Later />, fetch);
    await settle();
    expect(() => seen.setState("x".repeat(2000))).toThrow(RangeError);
    await React.act(async () => enable(true));
    await settle();
    await React.act(async () => FakeSocket.last.open());
    expect(FakeSocket.last.said("state").map((f) => f.d)).toEqual([{ room: "lobby" }]);
  });

  it("joinRoom needs no provider, and is null where no app is served", () => {
    servePage();
    const room = joinRoom("a:b");
    if (room) joined.push(room);
    expect(FakeSocket.last.url).toContain("/__oxy/rooms/a%3Ab");
    servePage(null); // `pnpm dev`
    expect(joinRoom("a:b")).toBeNull();
  });
});

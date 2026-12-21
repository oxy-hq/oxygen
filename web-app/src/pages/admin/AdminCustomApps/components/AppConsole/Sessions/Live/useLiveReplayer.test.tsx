// @vitest-environment jsdom
import { cleanup, render, waitFor } from "@testing-library/react";
import { EventType, type eventWithTime, IncrementalSource } from "rrweb";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { useLiveReplayer } from "./useLiveReplayer";

/**
 * The real rrweb `Replayer`, not the stand-in the other console tests use: what is checked
 * here is rrweb's own behaviour in live mode. An event older than the live playhead is
 * applied at once, as a "sync" cast; with rrweb's default `useVirtualDom: true` a sync
 * mutation lands in a virtual DOM that only `play()` writes back to the page, and live
 * mode never calls it, so the stage would keep showing an old screen while it says "Live".
 */

// jsdom has no `HTMLIFrameElement.sandbox` token list, and rrweb rebuilds a page only into
// an iframe whose `sandbox` reads exactly `allow-same-origin`. Read it off the attribute,
// as a browser does.
beforeAll(() => {
  if ("sandbox" in HTMLIFrameElement.prototype) return;
  Object.defineProperty(HTMLIFrameElement.prototype, "sandbox", {
    configurable: true,
    get(this: HTMLIFrameElement) {
      return (this.getAttribute("sandbox") ?? "").split(/\s+/).filter(Boolean);
    }
  });
});

afterEach(cleanup);

let live: ReturnType<typeof useLiveReplayer>;
const Stage = () => {
  live = useLiveReplayer();
  return <div ref={live.stageRef} />;
};

const T = Date.now();
const H1_TEXT = 7;
const BODY = 5;

const meta = (timestamp: number) =>
  ({
    type: EventType.Meta,
    timestamp,
    data: { href: "http://app.test/", width: 1024, height: 700 }
  }) as eventWithTime;

/** The page as the recorder first saw it: an `h1` that says "Home". */
const fullSnapshot = (timestamp: number) =>
  ({
    type: EventType.FullSnapshot,
    timestamp,
    data: {
      node: {
        type: 0,
        id: 1,
        childNodes: [
          { type: 1, id: 2, name: "html", publicId: "", systemId: "" },
          {
            type: 2,
            id: 3,
            tagName: "html",
            attributes: {},
            childNodes: [
              { type: 2, id: 4, tagName: "head", attributes: {}, childNodes: [] },
              {
                type: 2,
                id: BODY,
                tagName: "body",
                attributes: {},
                childNodes: [
                  {
                    type: 2,
                    id: 6,
                    tagName: "h1",
                    attributes: {},
                    childNodes: [{ type: 3, id: H1_TEXT, textContent: "Home" }]
                  }
                ]
              }
            ]
          }
        ]
      },
      initialOffset: { top: 0, left: 0 }
    }
  }) as eventWithTime;

/** The person moves to another screen: the heading's text changes. */
const heading = (timestamp: number, value: string) =>
  ({
    type: EventType.IncrementalSnapshot,
    timestamp,
    data: {
      source: IncrementalSource.Mutation,
      texts: [{ id: H1_TEXT, value }],
      attributes: [],
      removes: [],
      adds: []
    }
  }) as eventWithTime;

/** A node added to the page, as an answer appearing on a screen. */
const added = (timestamp: number, id: number, text: string) =>
  ({
    type: EventType.IncrementalSnapshot,
    timestamp,
    data: {
      source: IncrementalSource.Mutation,
      texts: [],
      attributes: [],
      removes: [],
      adds: [
        {
          parentId: BODY,
          nextId: null,
          node: { type: 2, id, tagName: "p", attributes: {}, childNodes: [] }
        },
        { parentId: id, nextId: null, node: { type: 3, id: id + 1, textContent: text } }
      ]
    }
  }) as eventWithTime;

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

const stageDocument = (container: HTMLElement) => {
  const doc = container.querySelector("iframe")?.contentDocument;
  if (!doc) throw new Error("no replay iframe on the stage");
  return doc;
};

const seen = (doc: Document) => ({
  h1: doc.querySelector("h1")?.textContent ?? null,
  added: [...doc.querySelectorAll("p")].map((p) => p.textContent)
});

describe("useLiveReplayer with rrweb's real replayer", () => {
  it("a watcher who opens after the page changed sees it as it is now", async () => {
    const { container } = render(<Stage />);
    // The first read: the page, then what they did on it. Everything but the newest
    // event is older than the live baseline, so rrweb applies it at once.
    live.push([
      meta(T),
      fullSnapshot(T + 1),
      heading(T + 500, "Long"),
      added(T + 800, 20, "answered"),
      added(T + 1000, 30, "answered again")
    ]);
    const doc = stageDocument(container);
    await waitFor(() =>
      expect(seen(doc)).toEqual({ h1: "Long", added: ["answered", "answered again"] })
    );
  });

  it("a batch that comes in late, and everything after it, reaches the page", async () => {
    const { container } = render(<Stage />);
    const start = Date.now();
    live.push([meta(start), fullSnapshot(start + 1)]);
    const doc = stageDocument(container);
    await waitFor(() => expect(seen(doc).h1).toBe("Home"));

    // After a quiet spell the next read brings events the live clock has already passed.
    await sleep(120);
    live.push([heading(start + 2, "Long"), added(start + 3, 20, "answered")]);
    await waitFor(() => expect(seen(doc)).toEqual({ h1: "Long", added: ["answered"] }));

    // And what they do next, still ahead of the clock, plays on the page.
    live.push([heading(Date.now() + 40, "Short")]);
    await waitFor(() => expect(seen(doc).h1).toBe("Short"));
  });
});

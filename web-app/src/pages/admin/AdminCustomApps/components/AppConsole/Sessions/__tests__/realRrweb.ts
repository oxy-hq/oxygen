import { EventType, type eventWithTime, IncrementalSource } from "rrweb";

/**
 * What a test needs to run rrweb's real `Replayer` in jsdom, and a recording small enough
 * to read: a page whose `h1` names the screen the person is on.
 *
 * jsdom has no `HTMLIFrameElement.sandbox` token list, and rrweb rebuilds a page only into
 * an iframe whose `sandbox` reads exactly `allow-same-origin`. `allowSandboxedIframes`
 * reads it off the attribute, as a browser does.
 */
export function allowSandboxedIframes() {
  if ("sandbox" in HTMLIFrameElement.prototype) return;
  Object.defineProperty(HTMLIFrameElement.prototype, "sandbox", {
    configurable: true,
    get(this: HTMLIFrameElement) {
      return (this.getAttribute("sandbox") ?? "").split(/\s+/).filter(Boolean);
    }
  });
}

const H1_TEXT = 7;

export const meta = (timestamp: number) =>
  ({
    type: EventType.Meta,
    timestamp,
    data: { href: "http://app.test/", width: 1024, height: 700 }
  }) as eventWithTime;

/** The page as the recorder first saw it: an `h1` that says "Home". */
export const fullSnapshot = (timestamp: number) =>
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
                id: 5,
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
export const screenChange = (timestamp: number, name: string) =>
  ({
    type: EventType.IncrementalSnapshot,
    timestamp,
    data: {
      source: IncrementalSource.Mutation,
      texts: [{ id: H1_TEXT, value: name }],
      attributes: [],
      removes: [],
      adds: []
    }
  }) as eventWithTime;

/** A click on the heading: input the recorder sees, which changes nothing on the page. */
export const click = (timestamp: number) =>
  ({
    type: EventType.IncrementalSnapshot,
    timestamp,
    data: { source: IncrementalSource.MouseInteraction, type: 2, id: 6, x: 10, y: 10 }
  }) as eventWithTime;

/** The screen the replay iframe on `container` shows, or `null` before a page is drawn. */
export const shownScreen = (container: HTMLElement): string | null =>
  container.querySelector("iframe")?.contentDocument?.querySelector("h1")?.textContent ?? null;

import {
  createContext,
  type ReactNode,
  useContext,
  useLayoutEffect,
  useRef,
  useState
} from "react";
import { createPortal } from "react-dom";
import { cn } from "@/libs/shadcn/utils";

/**
 * Where a page's bar goes while the top bar has room for it: the top bar's own element,
 * or `null` while it is too narrow (or outside the admin layout).
 */
const PageBarTarget = createContext<HTMLElement | null>(null);

export const AdminPageBarTargetProvider = PageBarTarget.Provider;

/**
 * A browser page's one bar: the line that summarises what it holds (`summary`) and its
 * controls (`children`: the filter box, a create button, a live indicator).
 *
 * Every column browser drew this as its own 40px row under the top bar, while the top
 * bar's middle (breadcrumb on the left, the console's own controls on the right) sat
 * empty: two rows of chrome where one fits. So while the top bar is wide enough the bar
 * renders **into** it (a portal into `AdminTopbar`'s slot), and the row is gone; when it
 * is not (a phone, a narrow window with the rail open), it falls back to the row it
 * always was. The same elements and `data-testid`s either way, so a test or a flow does
 * not care where it landed, and the controls keep their state (an open dialog, a
 * half-typed filter) as it moves.
 */
export function AdminPageBar({
  summary,
  children,
  className,
  "data-testid": dataTestId
}: {
  /** The surface's one line. Truncates first when space runs out. */
  summary?: ReactNode;
  /** The controls, right-aligned; they never shrink. */
  children?: ReactNode;
  /** Extra classes for the bar while it is in its own row (not in the top bar). */
  className?: string;
  "data-testid"?: string;
}) {
  const target = useContext(PageBarTarget);
  // One DOM node for the bar's whole life, which React always portals into; the node
  // itself is what moves between the top bar's slot and the in-page row. Rendering the
  // two placements as two different elements (as this first did) made React remount the
  // controls on every move, which closed an open Create-org dialog and dropped what had
  // been typed into it.
  const [node] = useState(() => document.createElement("div"));
  const row = useRef<HTMLElement>(null);
  const refocus = useRef<HTMLElement | null>(null);

  useLayoutEffect(() => {
    const host = target ?? row.current;
    if (!host) return;
    node.className = cn(BAR, !target && className);
    if (dataTestId) node.dataset.testid = dataTestId;
    host.appendChild(node);
    // A node leaving the document takes its focus with it: give it back, so typing in
    // a filter box carries on through a move.
    refocus.current?.focus();
    refocus.current = null;
    return () => {
      const focused = document.activeElement;
      if (focused instanceof HTMLElement && node.contains(focused)) refocus.current = focused;
      node.remove();
    };
  }, [target, node, className, dataTestId]);

  return (
    <>
      {/* Kept mounted (hidden) while the bar is in the top bar, so the node only ever
          moves by the effect above: had React removed the row, it would have taken the
          node out of the document first, and its focus with it, before the effect could
          see what had it. */}
      <header
        ref={row}
        className={cn("flex min-h-10 shrink-0 items-center border-b px-3", target && "hidden")}
      />
      {createPortal(
        <>
          {/* Block, not flex: a text node in a flex row is an anonymous item that never
              ellipsizes. */}
          <div
            className='min-w-0 flex-1 truncate text-muted-foreground text-xs tabular-nums'
            data-admin-page-bar-summary
          >
            {summary}
          </div>
          {children ? <div className='flex shrink-0 items-center gap-2'>{children}</div> : null}
        </>,
        node
      )}
    </>
  );
}

/** The bar's own layout, the same in either place. */
const BAR = "flex min-w-0 flex-1 items-center gap-2";

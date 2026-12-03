import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useLayoutEffect,
  useMemo,
  useState
} from "react";

/**
 * Every admin page has exactly one `<h1>`, whether or not it draws one.
 *
 * Pages built on `AdminPage` (or a detail header) draw their own. The column browsers —
 * Tenants, Custom apps, Compiles, Internal jobs, OLTP, Airhouse, Catalog, Observability —
 * are full-bleed frames whose column header already names the page to the eye, so they
 * drew none, and a screen reader's heading list on nine pages was empty.
 *
 * Rather than ask each of those pages to remember a hidden heading, the layout supplies
 * one: a component that draws an `<h1>` **registers** it here, and the layout draws a
 * visually hidden `<h1>` from the route map (`adminPageTitle`) only while nothing has.
 * Registration rather than a list of "browser" routes, because a list goes stale the day
 * someone converts the next page, and two `<h1>`s are as wrong as none.
 */
const HeadingContext = createContext<(() => () => void) | null>(null);

/** Hold the layout's count of drawn headings. */
export function AdminHeadingProvider({
  children,
  fallback
}: {
  children: ReactNode;
  /** The page's name, for the hidden heading. */
  fallback: string;
}) {
  const [drawn, setDrawn] = useState(0);
  const register = useCallback(() => {
    setDrawn((n) => n + 1);
    return () => setDrawn((n) => n - 1);
  }, []);
  const value = useMemo(() => register, [register]);
  return (
    <HeadingContext.Provider value={value}>
      {drawn === 0 && (
        <h1 className='sr-only' data-testid='admin-page-heading-fallback'>
          {fallback}
        </h1>
      )}
      {children}
    </HeadingContext.Provider>
  );
}

/** Call from any component that draws the page's `<h1>`. A no-op outside the admin layout. */
export function useAdminHeading(): void {
  const register = useContext(HeadingContext);
  useLayoutEffect(() => register?.(), [register]);
}

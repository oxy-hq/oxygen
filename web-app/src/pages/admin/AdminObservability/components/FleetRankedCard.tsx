import { money } from "../format";
import { IdleList, RankedList } from "./RankedList";
import { type FleetRankedList, LIST_TOP } from "./useFleetRankedList";

/** The one-line fold under a list: what is hidden, and the control that opens it. */
const Fold = ({
  text,
  action,
  onClick,
  testId
}: {
  text: string;
  action: string | null;
  onClick: () => void;
  testId: string;
}) => (
  <div
    className='flex items-center justify-between gap-3 border-border/60 border-t px-4 py-1.5 text-muted-foreground text-xs'
    data-testid={testId}
  >
    <span>{text}</span>
    {action ? (
      // A text action, not a `Button`: the shared button sets its own type
      // size, and a fold's control should read at the fold's size.
      <button
        type='button'
        onClick={onClick}
        className=' px-1 font-medium text-foreground underline-offset-2 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/50'
      >
        {action}
      </button>
    ) : null}
  </div>
);

const RankedFold = ({ list }: { list: FleetRankedList }) => {
  const { searching, folded, expanded, matched, foldedTotal } = list;
  if (searching || folded.length === 0) return null;
  return (
    <Fold
      testId='admin-observability-ranked-fold'
      text={
        expanded
          ? `Showing all ${matched.length} active organizations.`
          : `${folded.length} more active, ${money(foldedTotal)} between them.`
      }
      action={expanded ? `Top ${LIST_TOP}` : `Show all ${matched.length}`}
      onClick={list.toggleExpanded}
    />
  );
};

const IdleFold = ({
  list,
  hrefFor
}: {
  list: FleetRankedList;
  hrefFor: (orgId: string) => string;
}) => {
  const { idleMatched, showIdle, searching } = list;
  if (idleMatched.length === 0) return null;
  return (
    <>
      <Fold
        testId='admin-observability-idle-fold'
        text={`${idleMatched.length} idle: no spend, runs or app traffic.`}
        action={showIdle || searching ? null : "Show"}
        onClick={list.toggleIdle}
      />
      {showIdle || searching ? <IdleList rows={idleMatched} hrefFor={hrefFor} /> : null}
    </>
  );
};

/** The ranked list beside the map: the top of the ranking, then its folds. */
export const FleetRankedCard = ({
  total,
  query,
  list,
  activeId,
  onActive,
  hrefFor
}: {
  total: number;
  query: string;
  list: FleetRankedList;
  activeId: string | null;
  onActive: (id: string | null) => void;
  hrefFor: (orgId: string) => string;
}) => (
  <section className=' border border-border/60 bg-card'>
    <header className='flex items-baseline justify-between gap-4 border-border/60 border-b px-4 py-2.5'>
      <h3 className='font-semibold text-md'>Highest cost to serve</h3>
      <span className='text-muted-foreground text-xs tabular-nums'>of {money(total)}</span>
    </header>
    {list.listed.length === 0 ? (
      <p
        className='px-4 py-6 text-center text-muted-foreground text-xs'
        data-testid='admin-observability-ranked-none'
      >
        No active organization matches &ldquo;{query.trim()}&rdquo;.
      </p>
    ) : (
      <RankedList
        rows={list.listed}
        scaleMax={list.scaleMax}
        activeId={activeId}
        onActive={onActive}
        hrefFor={hrefFor}
      />
    )}
    <RankedFold list={list} />
    <IdleFold list={list} hrefFor={hrefFor} />
  </section>
);

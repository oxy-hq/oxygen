import { Badge } from "@/components/ui/shadcn/badge";
import type { DecisionSearchView } from "@/types/decision";
import { journeyOf, searchIdOf } from "../../search";

/** The rounds this candidate was ranked in, where it placed, and whether it went on. */
export default function JourneyCard({
  ordinal,
  search,
  error,
  pending
}: {
  ordinal: number;
  search: DecisionSearchView | undefined;
  error: Error | null;
  pending: boolean;
}) {
  const body = () => {
    if (error) return <p className='text-destructive text-sm'>{error.message}</p>;
    if (pending || !search) return <p className='text-muted-foreground text-sm'>Loading…</p>;
    if (!search.trace) return <p className='text-muted-foreground text-sm'>{search.reach}</p>;
    const id = searchIdOf(search.trace, ordinal);
    const steps = id === null ? [] : journeyOf(search.trace, id);
    if (steps.length === 0)
      return (
        <p className='text-muted-foreground text-sm'>
          The search did not rank this candidate; it was scored outside the rounds.
        </p>
      );
    return (
      <ol className='flex flex-col gap-1.5 text-sm'>
        {steps.map((s) => (
          <li key={s.round} className='flex flex-wrap items-center gap-2'>
            <span className='w-16 text-muted-foreground'>Round {s.round}</span>
            <span className='tabular-nums'>
              #{s.rank} of {s.of} on {s.scenarios} scenarios
            </span>
            {s.kept ? (
              <Badge variant='secondary'>{s.last ? "made the top" : "kept"}</Badge>
            ) : (
              <Badge variant='outline' className='text-muted-foreground'>
                {s.last ? "not in the top" : "cut here"}
              </Badge>
            )}
          </li>
        ))}
      </ol>
    );
  };
  return (
    <section
      aria-label='Through the search'
      className='rounded-md border p-3'
      data-testid='decision-candidate-journey'
    >
      <h2 className='mb-2 font-semibold text-sm'>Through the search</h2>
      {body()}
    </section>
  );
}

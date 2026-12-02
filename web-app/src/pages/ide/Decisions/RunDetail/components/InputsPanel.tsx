import { cn } from "@/libs/shadcn/utils";
import type { DecisionInputNote, DecisionRunView } from "@/types/decision";

/** The caveats a note carries, in words; empty when the input is unremarkable. */
export function caveats(note: DecisionInputNote): string[] {
  const out: string[] = [];
  if (note.declared_spread) out.push("error is a declared spread, not learned");
  if (note.fitted_without_censoring) out.push("fitted without masking stockout days");
  if (note.independent) out.push("sampled independently of the other inputs");
  if (note.negative_draws) out.push(`${note.negative_draws} negative draws floored`);
  if (note.negative_draws_partial) out.push("negative draws not fully counted");
  return out;
}

/** Each platform input, flagged where it rests on an assumption, and when it was read. */
export default function InputsPanel({ run }: { run: DecisionRunView["run"] }) {
  const notes = Object.entries(run.input_notes ?? {});
  const asOf = Object.entries(run.inputs_as_of ?? {});
  return (
    <section aria-label='Inputs' className='flex flex-col gap-3 rounded-md border p-3'>
      <h2 className='font-semibold text-sm'>Inputs</h2>
      {notes.length === 0 && (
        <p className='text-muted-foreground text-sm'>
          {run.input_notes === null && (run.status === "queued" || run.status === "running")
            ? "Notes arrive when the run closes."
            : "No platform inputs: this decision reads only custom inputs."}
        </p>
      )}
      {notes.map(([name, note]) => {
        const flags = caveats(note);
        return (
          <div
            key={name}
            className={cn(
              "rounded-md border p-2.5 text-sm",
              flags.length > 0 && "border-warning/50 bg-warning/10"
            )}
            data-testid={`decision-input-${name}`}
          >
            <div className='flex justify-between gap-2'>
              <strong className='font-mono'>{name}</strong>
              <span className='text-muted-foreground text-xs'>
                {note.source}
                {note.group ? ` · ${note.group}` : ""}
              </span>
            </div>
            {note.history_steps !== undefined && (
              <div className='text-muted-foreground text-xs'>
                {note.observable_steps ?? note.history_steps} of {note.history_steps} history steps
                observable
              </div>
            )}
            {flags.length > 0 && <div className='mt-1 text-xs'>Assumed: {flags.join("; ")}</div>}
          </div>
        );
      })}
      {asOf.length > 0 && (
        <div className='text-muted-foreground text-xs'>
          As of: {asOf.map(([k, v]) => `${k} ${v}`).join(" · ")}
        </div>
      )}
    </section>
  );
}

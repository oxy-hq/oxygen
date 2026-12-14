import { AdminCount } from "@/pages/admin/components/AdminCount";
import type { FormField } from "@/services/api/appForms";
import { seconds, share } from "./formsView";

/** A share as a bar under its number: the eye finds the long one first. */
const ShareBar = ({ value, tone }: { value: number; tone: "warn" | "muted" }) => (
  <span className='mt-1 block h-1 w-full bg-muted' aria-hidden>
    <span
      className={
        tone === "warn" ? "block h-1 bg-status-warning-series" : "block h-1 bg-chart-seq-3"
      }
      style={{ width: `${value}%` }}
    />
  </span>
);

/**
 * One form's fields in the order people reach them: how many sessions used each,
 * the time it took, how often it was left empty or came back to, and how many
 * sessions gave up on the form there.
 */
export const FieldsTable = ({ fields }: { fields: FormField[] }) => {
  const started = Math.max(0, ...fields.map((f) => f.sessions));
  return (
    <div className='-m-3 overflow-x-auto'>
      <table className='w-full text-xs' data-testid='admin-app-form-fields'>
        <thead>
          <tr className='border-border/60 border-b text-left text-muted-foreground'>
            <th className='px-3 py-2 font-medium'>Field</th>
            <th className='px-3 py-2 text-right font-medium'>Reached</th>
            <th className='px-3 py-2 text-right font-medium'>Time</th>
            <th className='px-3 py-2 text-right font-medium'>Left blank</th>
            <th className='px-3 py-2 text-right font-medium'>Came back</th>
            <th className='w-32 px-3 py-2 text-right font-medium'>Gave up here</th>
          </tr>
        </thead>
        <tbody>
          {fields.map((f) => (
            <tr
              key={f.field}
              className='border-border/60 border-b last:border-b-0'
              data-testid={`admin-app-form-field-${f.field}`}
            >
              <td className='break-all px-3 py-1.5 font-mono'>{f.field}</td>
              <td className='px-3 py-1.5 text-right tabular-nums' title={`${f.sessions} sessions`}>
                {share(f.sessions, started)}%
                <ShareBar value={share(f.sessions, started)} tone='muted' />
              </td>
              <td className='px-3 py-1.5 text-right tabular-nums'>{seconds(f.medianMs)}</td>
              <td className='px-3 py-1.5 text-right tabular-nums'>
                <AdminCount value={f.leftBlank} />
              </td>
              <td className='px-3 py-1.5 text-right tabular-nums'>
                <AdminCount value={f.refilled} />
              </td>
              <td className='px-3 py-1.5 text-right tabular-nums'>
                <AdminCount value={f.dropOffs} />
                <ShareBar value={share(f.dropOffs, started)} tone='warn' />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
};

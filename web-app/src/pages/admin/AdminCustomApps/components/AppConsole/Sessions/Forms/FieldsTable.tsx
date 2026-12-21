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
 *
 * Shares are of `started`, the sessions that started the form (focused any of its
 * fields), not of the busiest field: six sessions in one field and four in another of a
 * form ten started is 60 % and 40 %. Who gave up is left out when nothing on the screen
 * says a form was done (`submitSignal`), since every session would read as giving up.
 */
export const FieldsTable = ({
  fields,
  started,
  submitSignal
}: {
  fields: FormField[];
  started: number;
  submitSignal: boolean;
}) => {
  // A field can never be reached by more sessions than started its form; a server whose
  // counts disagree is read against the larger.
  const total = Math.max(started, ...fields.map((f) => f.sessions));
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
            {submitSignal ? (
              <th className='w-32 px-3 py-2 text-right font-medium'>Gave up here</th>
            ) : null}
          </tr>
        </thead>
        <tbody>
          {fields.map((f) => (
            <FieldRow key={f.field} field={f} total={total} submitSignal={submitSignal} />
          ))}
        </tbody>
      </table>
    </div>
  );
};

const FieldRow = ({
  field: f,
  total,
  submitSignal
}: {
  field: FormField;
  total: number;
  submitSignal: boolean;
}) => (
  <tr
    className='border-border/60 border-b last:border-b-0'
    data-testid={`admin-app-form-field-${f.field}`}
  >
    <td className='break-all px-3 py-1.5 font-mono'>{f.field}</td>
    <td className='px-3 py-1.5 text-right tabular-nums' title={`${f.sessions} sessions`}>
      {share(f.sessions, total)}%
      <ShareBar value={share(f.sessions, total)} tone='muted' />
    </td>
    <td className='px-3 py-1.5 text-right tabular-nums'>{seconds(f.medianMs)}</td>
    <td className='px-3 py-1.5 text-right tabular-nums'>
      <AdminCount value={f.leftBlank} />
    </td>
    <td className='px-3 py-1.5 text-right tabular-nums'>
      <AdminCount value={f.refilled} />
    </td>
    {submitSignal ? (
      <td className='px-3 py-1.5 text-right tabular-nums'>
        <AdminCount value={f.dropOffs} />
        <ShareBar value={share(f.dropOffs, total)} tone='warn' />
      </td>
    ) : null}
  </tr>
);

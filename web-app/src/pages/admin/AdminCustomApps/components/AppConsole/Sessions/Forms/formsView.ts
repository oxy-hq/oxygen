import type { FormField, FormSummary } from "@/services/api/appForms";

/** A form as a person would name it: its own name, or "Fields on <screen>" for
 *  fields that are not inside a `<form>`. */
export const formName = (f: Pick<FormSummary, "form" | "path">): string =>
  f.form || `Fields on ${f.path}`;

/** The key a picked form is held by: a screen can have several forms. */
export const formKey = (f: Pick<FormSummary, "form" | "path">): string =>
  `${f.path}\u0000${f.form}`;

/** Share of sessions that submitted, of those that started, 0–100. A form submitted
 *  without a field touched (a one-button form) counts as complete. */
export const completion = (f: Pick<FormSummary, "started" | "submitted">): number =>
  f.started === 0 ? 0 : Math.min(100, Math.round((f.submitted / f.started) * 100));

/** Whether the form's screen says when a form is done, so finishing and giving up can be
 *  told apart. A server that does not say is read as before. */
export const hasSubmitSignal = (f: Pick<FormSummary, "submitSignal">): boolean =>
  f.submitSignal !== false;

/** `n` of `total` as a whole percent. */
export const share = (n: number, total: number): number =>
  total === 0 ? 0 : Math.round((n / total) * 100);

/** A duration the way a person reads it: "0.8 s", "12 s", "2 min 5 s". */
export function seconds(ms: number): string {
  if (ms < 10_000) return `${(ms / 1000).toFixed(1)} s`;
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s} s`;
  const rest = s % 60;
  return rest ? `${Math.floor(s / 60)} min ${rest} s` : `${Math.floor(s / 60)} min`;
}

/** The field people leave the form from most, when one stands out (more than any
 *  other, not tied): the form's biggest leak, said in a line above the table. */
export function biggestLeak(fields: FormField[]): FormField | null {
  const [top, next] = [...fields].sort((a, b) => b.dropOffs - a.dropOffs);
  if (!top || top.dropOffs === 0) return null;
  return next && next.dropOffs === top.dropOffs ? null : top;
}

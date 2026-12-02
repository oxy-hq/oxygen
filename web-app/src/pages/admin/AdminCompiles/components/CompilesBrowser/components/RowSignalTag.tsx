import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import type { RowSignal } from "../../../compilesBrowserModel";

/** A column row's trailing signal: the toned word, the quiet word, or nothing. */
export const RowSignalTag = ({ signal, title }: { signal: RowSignal; title: string }) => {
  if (!signal) return null;
  if (signal.kind === "problem") return <AdminToneTag problem={signal.problem} title={title} />;
  return (
    <span className='shrink-0 tabular-nums opacity-60' title={title}>
      {signal.text}
    </span>
  );
};

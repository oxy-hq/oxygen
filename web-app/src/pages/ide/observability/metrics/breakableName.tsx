import { Fragment, type ReactNode } from "react";

/**
 * A dotted, snake_case metric name with a line-break chance after each `.` and `_`, so a
 * long name wraps between its parts ("labor.cost_pct_of_" / "sales") rather than inside a
 * word. `<wbr>` is not copied with the text, unlike a zero-width space.
 */
export function breakableName(name: string): ReactNode[] {
  let offset = 0;
  return name.split(/(?<=[._])/).map((part) => {
    const at = offset;
    offset += part.length;
    return (
      <Fragment key={at}>
        {at > 0 && <wbr />}
        {part}
      </Fragment>
    );
  });
}

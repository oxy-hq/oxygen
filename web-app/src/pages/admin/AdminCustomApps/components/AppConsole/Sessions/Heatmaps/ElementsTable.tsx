import { AdminCount } from "@/pages/admin/components/AdminCount";
import type { HeatmapElement } from "@/services/api/appHeatmaps";
import { undrawnClicksOf } from "./drawnClicks";

/**
 * Clicks on an element that the map does not show, because they were in another region
 * than the one drawn: the table counts every region, the map one.
 */
const UndrawnMark = ({ element }: { element: HeatmapElement }) => {
  const undrawn = undrawnClicksOf(element);
  if (!undrawn) return null;
  return (
    <span
      className='block font-sans text-muted-foreground'
      data-testid='admin-app-heatmap-element-undrawn'
    >
      {undrawn >= element.clicks ? "Not on the map" : `${undrawn.toLocaleString()} not on the map`}
    </span>
  );
};

/** The screen's most-clicked elements, by a descriptor of the element, never its text. */
export const ElementsTable = ({ elements }: { elements: HeatmapElement[] }) =>
  elements.length === 0 ? (
    <p className='text-muted-foreground text-xs' data-testid='admin-app-heatmap-elements-empty'>
      No element was named for these clicks.
    </p>
  ) : (
    <div className='-m-3'>
      <table className='w-full text-xs' data-testid='admin-app-heatmap-elements'>
        <thead>
          <tr className='border-border/60 border-b text-left text-muted-foreground'>
            <th className='px-3 py-2 font-medium'>Element</th>
            <th className='px-3 py-2 text-right font-medium'>Clicks</th>
            <th className='px-3 py-2 text-right font-medium'>Sessions</th>
          </tr>
        </thead>
        <tbody>
          {elements.map((e) => (
            <tr key={e.element} className='border-border/60 border-b last:border-b-0'>
              <td className='break-all px-3 py-1.5 font-mono'>
                {e.element}
                <UndrawnMark element={e} />
              </td>
              <td className='px-3 py-1.5 text-right tabular-nums'>
                <AdminCount value={e.clicks} />
              </td>
              <td className='px-3 py-1.5 text-right tabular-nums'>
                <AdminCount value={e.sessions} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );

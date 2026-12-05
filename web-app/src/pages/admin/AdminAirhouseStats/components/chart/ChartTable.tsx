import type { ChartLayer } from "./chartModel";

/** The series as a table for a screen reader, since the plot itself is a picture. */
export const ChartTable = ({
  caption,
  labels,
  layers,
  format
}: {
  caption: string;
  /** One time label per point. */
  labels: string[];
  layers: ChartLayer[];
  format: (n: number) => string;
}) => (
  <table className='sr-only' data-testid='admin-airhouse-monitor-chart-table'>
    <caption>{caption}</caption>
    <thead>
      <tr>
        <th scope='col'>Time</th>
        {layers.map((layer) => (
          <th key={layer.id} scope='col'>
            {layer.label}
          </th>
        ))}
      </tr>
    </thead>
    <tbody>
      {labels.map((label, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: one row per point, in order
        <tr key={i}>
          <th scope='row'>{label}</th>
          {layers.map((layer) => (
            <td key={layer.id}>
              {layer.values[i] === null ? "no data" : format(layer.values[i] as number)}
            </td>
          ))}
        </tr>
      ))}
    </tbody>
  </table>
);

import { type KeyboardEvent, type PointerEvent, useState } from "react";
import { nearestIndex } from "./chartModel";

/** Where a key moves the cursor to from `from`, or `undefined` for a key that does nothing. */
function stepFor(key: string, last: number): ((from: number | null) => number | null) | undefined {
  switch (key) {
    case "ArrowLeft":
      return (from) => (from === null ? last : Math.max(from - 1, 0));
    case "ArrowRight":
      return (from) => (from === null ? last : Math.min(from + 1, last));
    case "Home":
      return () => 0;
    case "End":
      return () => last;
    case "Escape":
      return () => null;
    default:
      return undefined;
  }
}

/**
 * Which point of the chart the reader is on, from the pointer or the arrow keys.
 * `null` is "none": the readout is empty and the rule is not drawn.
 */
export function useChartCursor(count: number, bars: boolean) {
  const [index, setIndex] = useState<number | null>(null);

  const onPointerMove = (event: PointerEvent<HTMLElement>) => {
    const box = event.currentTarget.getBoundingClientRect();
    if (box.width <= 0) return;
    const next = nearestIndex((event.clientX - box.left) / box.width, count, bars);
    setIndex(next < 0 ? null : next);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (count === 0) return;
    const last = count - 1;
    const step = stepFor(event.key, last);
    if (!step) return;
    event.preventDefault();
    setIndex(step);
  };

  return {
    index: index !== null && index < count ? index : null,
    onPointerMove,
    onPointerLeave: () => setIndex(null),
    onBlur: () => setIndex(null),
    onKeyDown
  };
}

/**
 * The letters an app's rail tile shows when the app has no icon: the first letter of its
 * first two words ("Catering Orders" -> "CO"), or one letter for a one-word name. The same
 * rule as Oxygen's own `AppMark` monogram, so an app's tile reads alike on Oxygen's rail and
 * on the rail inside every app.
 */
export function railMonogram(name: string): string {
  const words = name.trim().split(/\s+/).filter(Boolean);
  const first = words[0]?.[0] ?? "?";
  const second = words.length > 1 ? (words[1]?.[0] ?? "") : "";
  return (first + second).toUpperCase();
}

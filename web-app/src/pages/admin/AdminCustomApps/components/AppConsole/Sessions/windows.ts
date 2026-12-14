/** The windows every Sessions tab reads over: what a picker offers and how a sentence names it. */
export const WINDOWS = [
  { value: 24, label: "24h", phrase: "24 hours" },
  { value: 168, label: "7d", phrase: "7 days" },
  { value: 720, label: "30d", phrase: "30 days" }
] as const;

export type ReplayWindow = (typeof WINDOWS)[number];

export const windowOf = (hours: number): ReplayWindow =>
  WINDOWS.find((w) => w.value === hours) ?? WINDOWS[1];

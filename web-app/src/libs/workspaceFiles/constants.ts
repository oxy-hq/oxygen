// Reuse a single collator for faster, locale-aware, case-insensitive comparisons
export const NAME_COLLATOR = new Intl.Collator(undefined, {
  sensitivity: "base",
  numeric: true
});

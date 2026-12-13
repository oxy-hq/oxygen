import { formatCount } from "@/pages/admin/utils";
import { formatUsd } from "@/pages/ide/coordinator/components/utils";

// en-US on purpose, like the console's counts: one "1.2M" for everyone.
const COMPACT = new Intl.NumberFormat("en-US", { notation: "compact", maximumFractionDigits: 1 });

/** Tokens in and out as one compact figure: "950", "1.2M". */
export const compactTokens = (input: number, output: number): string =>
  COMPACT.format(input + output);

/** A cost as "$45.37", "$0" for nothing spent, or "cost unknown" when the server could not price a model. */
export const costLabel = (usd: number | null): string => {
  if (usd === null) return "cost unknown";
  return usd === 0 ? "$0" : formatUsd(usd);
};

/** "claude-sonnet-5-5 (1,200), claude-haiku-5-5 (8)". */
export const modelsLine = (models: { model: string; calls: number }[]): string =>
  models.map((m) => `${m.model} (${formatCount(m.calls)})`).join(", ");

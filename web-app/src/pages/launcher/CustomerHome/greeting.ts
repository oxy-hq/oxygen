import { getGreeting } from "@/libs/utils/greeting";

/**
 * The first word of a person's name, for a greeting. `null` when the name is empty
 * or is really an email address (accounts created from an email alone carry it as
 * their name), so the greeting is "Good morning" rather than "Good morning, priya@…".
 */
export function firstName(name: string | null | undefined): string | null {
  const trimmed = name?.trim();
  if (!trimmed || trimmed.includes("@")) return null;
  return trimmed.split(/\s+/)[0] ?? null;
}

/**
 * "Good afternoon, Priya", or "Good afternoon" without a usable name. The part of
 * the day is read in `timeZone`, the workspace's, so the greeting agrees with the
 * top bar's clock rather than with the viewer's laptop.
 */
export function homeGreeting(
  name: string | null | undefined,
  now: Date = new Date(),
  timeZone?: string
): string {
  const first = firstName(name);
  const greeting = getGreeting(now, timeZone);
  return first ? `${greeting}, ${first}` : greeting;
}

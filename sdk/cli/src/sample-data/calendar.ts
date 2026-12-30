/**
 * The days the made-up data covers. A day is a whole number, counted from
 * 1 January 1970, so that it can go into a seed.
 */

import type { Every } from "./row-shape.js";

const DAY = 86_400_000;

export const dayOf = (instant: number): number => Math.floor(instant / DAY);

/** `2026-12-25`. */
export const dayText = (day: number): string => new Date(day * DAY).toISOString().slice(0, 10);

/** `2026-12`. */
export const monthText = (day: number): string => dayText(day).slice(0, 7);

/** 20261225. */
export const dayNumber = (day: number): number => Number(dayText(day).replaceAll("-", ""));

/** The first day of the month `months` after the one `day` is in. */
function monthStart(day: number, months = 0): number {
  const date = new Date(day * DAY);
  return Date.UTC(date.getUTCFullYear(), date.getUTCMonth() + months, 1) / DAY;
}

/** 0 is Sunday. */
export const weekday = (day: number): number => (((day + 4) % 7) + 7) % 7;

export interface Calendar {
  /** The instant that is "now", in milliseconds. */
  now: number;
  today: number;
  /** The first day with data. */
  since: number;
}

/** Two full years back, to the start of that month: any "against last year" finds its other half. */
export const calendarAt = (now: number): Calendar => {
  const today = dayOf(now);
  return { now, today, since: monthStart(today, -24) };
};

/** Every day, week or month with data, the latest first. */
export function daysWithData({ today, since }: Calendar, every: Every): number[] {
  const days: number[] = [];
  let day = every === "day" ? today : startOf(today, every);
  while (day >= since) {
    days.push(day);
    day = every === "month" ? monthStart(day, -1) : day - (every === "week" ? 7 : 1);
  }
  return days;
}

/** Sunday first: people shop at the end of the week. */
const WEEK = [0.95, 0.86, 0.88, 0.92, 0.98, 1.2, 1.24];

/** How far above or below the usual a day is: by weekday, and a little more every month. */
export function dayFactor(day: number, { today }: Calendar): number {
  return (WEEK[weekday(day)] as number) * (1 + 0.0004 * (day - today));
}

/** The day on which the month or the week of `day` began; a week begins on Monday. */
export const startOf = (day: number, every: "week" | "month"): number =>
  every === "month" ? monthStart(day) : day - ((weekday(day) + 6) % 7);

/** The first and the last day of the day, week or month that begins on `day`. */
export function periodOf(day: number, every: Every): [first: number, last: number] {
  if (every === "month") return [day, monthStart(day, 1) - 1];
  return [day, every === "week" ? day + 6 : day];
}

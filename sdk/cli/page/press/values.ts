/** What a person might put into a field, by its type, its limits, its label and what is in it. */

import { isSearch, labelOf, thing } from "./things.js";

const DAY = /^\d{4}-\d{2}-\d{2}/;

/** One less than what is there, so that it stays a price, a share or a year; one more at the start. */
function numberFor({ value, placeholder, min, max, step }: HTMLInputElement): string {
  const [by, least] = [Number(step) || 1, Number(min) || 0];
  // What an empty field shows may be what holds now: that once more is no change.
  const at = value.trim() || placeholder;
  if (!/\d/.test(at)) return String(Math.min(Math.max(least, 12), Number(max) || 12));
  const now = Number.parseFloat(at.replace(/[^\d.-]/g, ""));
  return String(Number((now - by > least ? now - by : now + by).toFixed(4)));
}

/** So much of a day such a field holds. */
const LENGTHS: Record<string, number> = { month: 7, date: 10, "datetime-local": 16 };

/** The day or month after the one that is there, or this one; else another that the field allows. */
function dayFor({ value, min, max, type }: HTMLInputElement): string {
  const length = LENGTHS[type] ?? 10;
  const by = (length < 10 ? 30 : 1) * 86_400_000;
  const noon = `${value.slice(0, 10)}${length < 10 ? "-15" : ""}T12:00:00Z`;
  const at = value ? Date.parse(noon) : Date.now() - by;
  const near = [at + by, at - by].map((ms) => new Date(ms).toISOString().slice(0, length));
  const isAllowed = (day: string) => day && day !== value && day >= min && (!max || day <= max);
  return [...near, min, max].find(isAllowed) ?? value;
}

const TEXTS: Array<[says: RegExp, text: string]> = [
  [/e-?mail/i, "sam@example.com"],
  [/phone|\btel\b|mobile/i, "415 555 0100"],
  [/url|link|website|https?:/i, "https://example.com/"],
  [/[$%#]|qty|quantity|price|cost|amount|count|hours|rate|numeric|decimal/i, "12"]
];

function textFor(field: HTMLInputElement): string {
  const { value, maxLength, inputMode, placeholder: shows, type, name } = field;
  const about = [labelOf(field), shows, name, type, inputMode].join(" ");
  if (LENGTHS[type] || DAY.test(value) || /yyyy-mm-dd/i.test(about)) return dayFor(field);
  if (/number|range/.test(type) || /^[$\s\d.,%-]+$/.test(value || shows)) return numberFor(field);
  // Another one like the one that is there: `Milk 2`, `kim2@example.com`.
  const another = value.includes("@") ? value.replace("@", "2@") : `${value} 2`;
  const text = value ? another : (TEXTS.find(([says]) => says.test(about))?.[1] ?? "Sample");
  return maxLength > 0 ? text.slice(-maxLength) : text;
}

export function valueFor(id: number): string {
  const field = thing(id);
  if (field instanceof HTMLSelectElement) {
    // The next choice there is, by its words, and not the empty one that asks to choose.
    const all = [...field.options].filter((one) => one.value !== "" && !one.disabled);
    return (all.find(({ index }) => index > field.selectedIndex) ?? all[0])?.label ?? "";
  }
  if (!(field instanceof HTMLInputElement)) return "Sample";
  const { type, value } = field;
  if (type === "time" || /^\d\d?:\d\d$/.test(value)) return value === "09:30" ? "10:30" : "09:30";
  // Most of what is looked through has an “a”.
  return isSearch(field) ? "a" : textFor(field);
}

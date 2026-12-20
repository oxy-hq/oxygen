/**
 * The date arithmetic of a staff grant: when it lapses and when its holder was last
 * seen. Pure, with `now` passed in, so a test pins the clock instead of racing it.
 */

const DAY_MS = 86_400_000;

/** A grant nobody has used for this long reads in the warn tone. */
export const STALE_AFTER_DAYS = 90;

export type ExpiryPreset = "none" | "7" | "30" | "90" | "date";

/** What the form holds: a preset, or a date the operator typed. */
export interface ExpiryChoice {
  preset: ExpiryPreset;
  /** `YYYY-MM-DD`, read only when `preset` is `date`. */
  date: string;
  /**
   * The grant's stored end, while the operator has not touched the field. The date shown
   * is only its calendar day, so sending it back would move the end to that day's last
   * second: an untouched field sends nothing and the server keeps the stored instant.
   */
  stored?: string;
}

export const NO_EXPIRY: ExpiryChoice = { preset: "none", date: "" };

export const EXPIRY_PRESET_OPTIONS: { value: ExpiryPreset; label: string }[] = [
  { value: "none", label: "None" },
  { value: "7", label: "7 days" },
  { value: "30", label: "30 days" },
  { value: "90", label: "90 days" },
  { value: "date", label: "Pick a date" }
];

const DATE_ONLY = /^(\d{4})-(\d{2})-(\d{2})$/;

/** The end of a calendar day in the viewer's zone: a grant "until the 5th" holds through it. */
const endOfLocalDay = (date: string): Date | null => {
  const m = DATE_ONLY.exec(date);
  if (!m) return null;
  const d = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]), 23, 59, 59);
  return Number.isNaN(d.getTime()) ? null : d;
};

/**
 * What to send as `expires_at`: an RFC 3339 instant, `null` for no expiry (which also
 * clears one), or `undefined` to leave the field out so the server keeps what is stored.
 */
export const resolveExpiry = (choice: ExpiryChoice, now: Date): string | null | undefined => {
  if (choice.stored) return undefined;
  if (choice.preset === "none") return null;
  if (choice.preset === "date") return endOfLocalDay(choice.date)?.toISOString() ?? null;
  return new Date(now.getTime() + Number(choice.preset) * DAY_MS).toISOString();
};

/** Why the form cannot send this choice, or null. The server refuses a past time too. */
export const expiryError = (choice: ExpiryChoice, now: Date): string | null => {
  // An untouched stored end is kept as it is, even one that has passed.
  if (choice.stored || choice.preset !== "date") return null;
  const end = endOfLocalDay(choice.date);
  if (!end) return "Pick a date.";
  return end.getTime() <= now.getTime() ? "That date has passed." : null;
};

/**
 * The form's starting point for a grant being edited: its stored expiry, shown as a date
 * and carried whole in `stored` until the operator changes the field.
 */
export const choiceFromExpiry = (expiresAt: string | null | undefined): ExpiryChoice => {
  if (!expiresAt) return NO_EXPIRY;
  const d = new Date(expiresAt);
  if (Number.isNaN(d.getTime())) return NO_EXPIRY;
  const pad = (n: number) => String(n).padStart(2, "0");
  return {
    preset: "date",
    date: `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`,
    stored: expiresAt
  };
};

export type ExpiryState = "none" | "live" | "expired";

export interface ExpiryLabel {
  state: ExpiryState;
  /** "—", "in 12 days" or "Expired". */
  text: string;
}

const plural = (n: number, noun: string) => `${n} ${noun}${n === 1 ? "" : "s"}`;

/** The "Expires" cell. The server's `expired` wins, so a skewed browser clock cannot revive a grant. */
export const expiryLabel = (
  expiresAt: string | null | undefined,
  expired: boolean | undefined,
  now: Date
): ExpiryLabel => {
  if (expired) return { state: "expired", text: "Expired" };
  if (!expiresAt) return { state: "none", text: "—" };
  const at = new Date(expiresAt).getTime();
  if (Number.isNaN(at)) return { state: "none", text: "—" };
  const left = at - now.getTime();
  if (left <= 0) return { state: "expired", text: "Expired" };
  if (left < DAY_MS) return { state: "live", text: "in under a day" };
  return { state: "live", text: `in ${plural(Math.ceil(left / DAY_MS), "day")}` };
};

const time = (iso: string | null | undefined): number | null => {
  if (!iso) return null;
  const t = new Date(iso).getTime();
  return Number.isNaN(t) ? null : t;
};

/** The later of the last sign-in and the last console action, or null when neither exists. */
export const lastSeenAt = (
  loginAt: string | null | undefined,
  actionAt: string | null | undefined
): string | null => {
  const login = time(loginAt);
  const action = time(actionAt);
  if (login === null && action === null) return null;
  return new Date(Math.max(login ?? -Infinity, action ?? -Infinity)).toISOString();
};

/** "today", "3 days ago": the age of an instant, in days, from `now`. */
export const agoLabel = (iso: string, now: Date): string => {
  const t = time(iso);
  if (t === null) return "—";
  const days = Math.floor((now.getTime() - t) / DAY_MS);
  if (days < 1) return "today";
  return `${plural(days, "day")} ago`;
};

/** The "Last seen" cell. */
export const lastSeenLabel = (
  loginAt: string | null | undefined,
  actionAt: string | null | undefined,
  now: Date
): string => {
  const seen = lastSeenAt(loginAt, actionAt);
  return seen ? agoLabel(seen, now) : "never signed in";
};

/**
 * Whether the grant has gone unused for `STALE_AFTER_DAYS`. A holder who never signed
 * in counts from when the grant was made, so a fresh grant is not flagged for waiting.
 */
export const isStaleGrant = (
  loginAt: string | null | undefined,
  actionAt: string | null | undefined,
  createdAt: string,
  now: Date
): boolean => {
  const since = time(lastSeenAt(loginAt, actionAt)) ?? time(createdAt);
  if (since === null) return false;
  return now.getTime() - since >= STALE_AFTER_DAYS * DAY_MS;
};

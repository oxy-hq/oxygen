/** The day a date column holds in each row, told from its name. */

import { USUAL_SPAN } from "./amounts.js";
import { periodOf, startOf } from "./calendar.js";
import { below, fraction, type Seed, stir } from "./chance.js";
import type { Column } from "./columns.js";
import { everyOfRow, type Maker, type Making, seeds, statesOf } from "./making.js";
import { inBulk, leadDays, OPEN_FOR, recordIn } from "./records.js";

const DAY = 86_400_000;
const MINUTE = 60_000;

/** A day, or nothing when it has not come yet. */
export type Day = number | null;

// ---- the days of a record, all of which follow from the one it was made on

/** What is still to come. */
const EXPECTED = /arrival|expected|(^|_)due|expir|promis|(^|_)eta(_|$)|next|need(ed)?_by|scheduled/;
const CAME = /receiv|receipt|deliver/;
/** What takes some days: orders between firms, and what has to be paid or worked on. */
const SLOW = /invoice|bill|claim|request|project|ticket/;
/** What happens to a record some days after it was made, at the soonest and at the latest. */
const AFTERWARDS: Array<[name: RegExp, from: number, to: number]> = [
  [/ship|sent|dispatch|start|approv|confirm|submit/, 0, 5],
  [/clos|complet|paid|finish|resolv|settl|respon|cancel/, 9, 45]
];

/** The day `column` holds for the record of each row; `undefined` for rows about none. */
function recordsDay(column: Column, making: Making): Maker<Day> | undefined {
  const { made, things: numbers } = making.keys;
  const { things, calendar } = making.everywhere;
  const record = making.shape.about[recordIn(making.shape.about, things)];
  const name = column.name.toLowerCase();
  if (!made || !record || /birth|hire/.test(name)) return undefined;
  const { today } = calendar;
  const base = (row: number): number => made[row % made.length] as number;
  const isExpected = EXPECTED.test(name);
  // What a customer buys in a shop is done the same day, and so is what has to have a day at once.
  const isSlow = inBulk(record.thing) || SLOW.test(record.thing);
  if (!isSlow || (column.required && !isExpected)) return base;
  const its = numbers.get(record.role) as Int32Array;
  const planned = (row: number): number => base(row) + leadDays(record.thing, its[row] as number);
  const seed = seeds(making, column, "day");
  if (isExpected) {
    return (row) => {
      const day = planned(row);
      // What is late gets a new date in most cases; the rest is what somebody has to chase.
      const isMoved = day < today && today - base(row) <= OPEN_FOR && fraction(seed(row)) < 0.75;
      return isMoved ? today + 1 + below(18, stir(seed(row), 1)) : day;
    };
  }
  if (CAME.test(name)) {
    const state = statesOf(making);
    return (row) => (state?.(row) === "none" ? null : Math.min(planned(row), today));
  }
  const [, from, to] = AFTERWARDS.find(([says]) => says.test(name)) ?? [];
  if (from === undefined || to === undefined) return base;
  return (row) => {
    const day = base(row) + from + below(to - from, seed(row));
    return day > today ? null : day;
  };
}

// ---- any other day

/** When a job last ran or a device was last heard of: a moment ago, or something is wrong. */
const JUST_NOW = /last_run|^ran_|last_seen|heartbeat|polled/;
/** The day data was last brought in, or runs through. */
const TODAY =
  /as_of|snapshot|through|window_end|last_day|built|refresh|loaded|synced|latest_day|exported|_aw_/;
const SAYS_TODAY = /same on every row|when the table was|last (rebuilt|refreshed|loaded)/;

const isToday = ({ name, says }: Column): boolean =>
  JUST_NOW.test(name) || TODAY.test(name.toLowerCase()) || SAYS_TODAY.test(says.toLowerCase());

/** The days a report covers are the same in every row: `report_start_date`, `period_end`. */
const COVERED =
  /^(period|window|report|range|export)_?(start|begin|from|end|to|through)(_date|_day)?$/;

/** `paid_month` beside `paid_on`: the day on which the row's own month or week began. */
const PERIOD_OF_DAY = /(?:^|_)(month|week)(?:_start)?$/;

type Way = (column: Column, making: Making) => Maker<Day> | undefined;

/** The day a row is about, the first one of its month or week, or the last so far. */
function rowsOwnDay({ name }: Column, making: Making): Maker<Day> | undefined {
  const { days } = making.keys;
  if (!days) return undefined;
  if (making.shape.day?.column === name) return (row) => days[row] as number;
  if (name === "last_day") {
    const every = everyOfRow(making);
    const { today } = making.everywhere.calendar;
    return (row) => Math.min(periodOf(days[row] as number, every(row))[1], today);
  }
  const [, period] = name.toLowerCase().match(PERIOD_OF_DAY) ?? [];
  return period ? (row) => startOf(days[row] as number, period as "week" | "month") : undefined;
}

/** The same in every row, or in every row about one stretch of days. */
function standingDay(column: Column, { keys, shape, everywhere }: Making): Maker<Day> | undefined {
  const { today } = everywhere.calendar;
  const name = column.name.toLowerCase();
  if (keys.days || !COVERED.test(name)) return isToday(column) ? () => today : undefined;
  const isEnd = /end|_to|through/.test(name);
  return (row) => {
    const [from, to] = shape.kinds?.covers?.[keys.kind?.[row] ?? 0] ?? [USUAL_SPAN - 1, 0];
    return today - (isEnd ? to : from);
  };
}

/** What the row of a day is about began long before: a store's `opened_on`, not a shift's `started_at`. */
const BEGAN = /birth|hire|(open|start)(?!ed_at)/;

/** Any other date of a row with a day of its own is that day. */
function besideDay({ name }: Column, { keys: { days } }: Making): Maker<Day> | undefined {
  return days && !BEGAN.test(name.toLowerCase()) ? (row) => days[row] as number : undefined;
}

/** Days before today, from a seed that follows from what the row is about; the first that fits. */
const AGO: Array<[name: RegExp, ago: (seed: Seed) => number]> = [
  // Some are late: a page about deliveries that shows none has nothing to show.
  [EXPECTED, (seed) => 8 - below(70, seed)],
  [
    /_from$|(^|_)start(_date|_day|_on)?$|^(first|since)|effective|valid_since/,
    (seed) => 60 + below(300, seed)
  ],
  // What has a beginning and an end goes on today.
  [/_to$|_until$|(^|_)end(_date|_day|_on)?$/, (seed) => -20 - below(300, seed)]
];
/** Any other is some time back: more of them recent than old. */
const recently = (seed: Seed): number =>
  1 + Math.floor(fraction(seed) * fraction(stir(seed, 1)) * 120);

const WAYS: Way[] = [rowsOwnDay, standingDay, recordsDay, besideDay];

/** The day of `column` in each row. */
export function dayMaker(column: Column, making: Making): Maker<Day> {
  for (const way of WAYS) {
    const made = way(column, making);
    if (made) return made;
  }
  const name = column.name.toLowerCase();
  const ago = AGO.find(([says]) => says.test(name))?.[1] ?? recently;
  const seed = seeds(making, column, `day|${name.replace(/^(last|latest)_/, "")}`);
  return (row) => making.everywhere.calendar.today - ago(seed(row));
}

/** As {@link dayMaker}, each day written the way `as` does. */
export const dayMakerAs =
  <T>(as: (day: number) => T) =>
  (column: Column, making: Making): Maker<T | null> => {
    const day = dayMaker(column, making);
    return (row) => {
      const one = day(row);
      return one === null ? null : as(one);
    };
  };

/** The instant of `column` in each row, in milliseconds: by day, and never after now. */
export function instantMaker(column: Column, making: Making): Maker<number | null> {
  const { now, today } = making.everywhere.calendar;
  if (isToday(column)) return () => now - (JUST_NOW.test(column.name) ? 4 : 125) * MINUTE;
  const day = dayMaker(column, making);
  // Two instants of one record on one day come in the order of the day.
  const seed = seeds(making, column, "hour", { day: true });
  return (row) => {
    const date = day(row);
    if (date === null) return null;
    const at = date * DAY + (8 * 60 + below(12 * 60, seed(row))) * MINUTE;
    const isAhead = at > now && at - now < DAY;
    return isAhead ? Math.max(today * DAY, now - below(180, seed(row)) * MINUTE) : at;
  };
}

// ---- days counted from a date

/** From which date of a record to which other some days are counted. */
const BETWEEN: Array<[name: RegExp, from: string, to: string]> = [
  [/^lead_days$|^days_to_\w*receipt$/, "made", "received"],
  [/arriv\w*_vs_\w*rece/, "arrival", "received"]
];

/** The days an order took, or came late: nothing as long as it has not come. */
export function daysBetween(column: Column, making: Making): Maker<Day> | undefined {
  const [, ...dates] = BETWEEN.find(([says]) => says.test(column.name)) ?? [];
  const [from, to] = dates.map((name) => recordsDay({ ...column, name }, making));
  if (!from || !to) return undefined;
  return (row) => {
    const [first, last] = [from(row), to(row)];
    return first === null || last === null ? null : last - first;
  };
}

/** `ordered` of `days_since_ordered`, `oldest_po` of `oldest_po_age_days`, nothing of `age_days`. */
const COUNTED_FROM = /days_since_(\w+)|^(?:(\w+)_)?age_days$/;

/** The days since the date of the row that `column` speaks of, or since its record was made. */
export function daysSince(column: Column, making: Making): Maker<Day> | undefined {
  const found = column.name.toLowerCase().match(COUNTED_FROM);
  if (!found) return undefined;
  const { today } = making.everywhere.calendar;
  const { made } = making.keys;
  const said = found[1] ?? found[2];
  if (!said) return made && ((row) => today - (made[row % made.length] as number));
  const date = [...making.table.columns.values()].find(
    ({ name, kind }) => kind.startsWith("date") && name.toLowerCase().startsWith(said.slice(0, 5))
  );
  const day = date && dayMaker(date, making);
  return (
    day &&
    ((row) => {
      const at = day(row);
      return at === null ? null : today - at;
    })
  );
}

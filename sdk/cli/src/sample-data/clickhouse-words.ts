/**
 * ClickHouse SQL, in words DuckDB understands. Only the functions that pages
 * use in practice: a text with another one cannot be read, and that is said.
 */

const SAME: Array<[theirs: RegExp, ours: string]> = [
  [/\banyLast\(/gi, "last("],
  [/\bany\(/gi, "any_value("],
  [/\bargMax\(/g, "arg_max("],
  [/\buniq(Exact)?\(/gi, "approx_count_distinct("],
  [/\btoStartOf(Month|Week|Year)\(/g, "date_trunc('$1', "],
  [/\btoDate(32)?\(/g, "ch_date("],
  [/\btoString\(/g, "ch_text("],
  [/\btoFloat(32|64)(OrZero|OrNull)?\(/g, "ch_number("],
  [/\btoU?Int(8|16|32|64)(OrZero|OrNull)?\(/g, "ch_whole("],
  [/\btoYYYYMMDD\(/g, "ch_day_number("],
  [/\btoYYYYMM\(/g, "ch_month_number("],
  [/\bif\(/g, "ch_if("],
  [/\bFINAL\b/g, ""],
  [/\bnullIf\(/g, "nullif("],
  [/\bifNull\(/g, "ifnull("],
  [/\bmatch\(/g, "regexp_matches("],
  [/\bempty\(/g, "ch_empty("],
  [/\bformatDateTime\(/g, "strftime("],
  [/\bgroupArray\(/g, "list("],
  [/\bgroupUniqArray\(/g, "list(DISTINCT "],
  [/\barrayElement\(/g, "list_extract("],
  [/\bparseDateTime\w*\(/g, "ch_time("],
  [/\bnow\('[^']*'\)/g, "now()"],
  [/\bNullable\((\w+)\)/g, "$1"],
  [/\bSETTINGS\s+[\w=, ]+$/i, ""],
  [/\bFORMAT\s+\w+\s*$/i, ""]
];

/** Functions of ours that do what theirs does. */
const MACROS = [
  `ch_date(x) AS CAST(CASE WHEN regexp_matches(CAST(x AS VARCHAR), '^\\d{8}$')
     THEN strptime(CAST(x AS VARCHAR), '%Y%m%d') ELSE TRY_CAST(x AS TIMESTAMP) END AS DATE)`,
  "ch_text(x) AS CAST(x AS VARCHAR)",
  "ch_number(x) AS coalesce(TRY_CAST(x AS DOUBLE), 0)",
  "ch_whole(x) AS coalesce(TRY_CAST(x AS BIGINT), 0)",
  "ch_day_number(x) AS CAST(strftime(CAST(x AS DATE), '%Y%m%d') AS BIGINT)",
  "ch_month_number(x) AS CAST(strftime(CAST(x AS DATE), '%Y%m') AS BIGINT)",
  "ch_if(c, a, b) AS CASE WHEN c THEN a ELSE b END",
  "ch_empty(x) AS (x IS NULL OR len(x) = 0)",
  "ch_time(x) AS CAST(x AS TIMESTAMP)",
  "toLastDayOfMonth(x) AS last_day(CAST(x AS DATE))",
  "toYear(x) AS year(CAST(x AS DATE))",
  "toQuarter(x) AS quarter(CAST(x AS DATE))",
  "toMonth(x) AS month(CAST(x AS DATE))",
  "toDayOfWeek(x) AS isodow(CAST(x AS DATE))",
  "toHour(x) AS hour(CAST(x AS TIMESTAMP))",
  `dateName(part, x) AS CASE part WHEN 'weekday' THEN dayname(CAST(x AS DATE))
     WHEN 'month' THEN monthname(CAST(x AS DATE))
     ELSE CAST(date_part(part, CAST(x AS TIMESTAMP)) AS VARCHAR) END`,
  "toUnixTimestamp(x) AS epoch(CAST(x AS TIMESTAMP))",
  "subtractDays(d, n) AS CAST(d AS DATE) - CAST(n AS INTEGER)",
  "addDays(d, n) AS CAST(d AS DATE) + CAST(n AS INTEGER)",
  "subtractMonths(d, n) AS CAST(d AS DATE) - to_months(CAST(n AS INTEGER))",
  "addMonths(d, n) AS CAST(d AS DATE) + to_months(CAST(n AS INTEGER))",
  "subtractYears(d, n) AS CAST(d AS DATE) - to_years(CAST(n AS INTEGER))",
  "splitByChar(c, x) AS string_split(x, c)",
  "replaceRegexpAll(x, a, b) AS regexp_replace(x, a, b, 'g')",
  "replaceAll(x, a, b) AS replace(x, a, b)",
  "arrayStringConcat(x, c) AS array_to_string(x, c)",
  "arraySort(list) AS list_sort(list)",
  "has(list, x) AS list_contains(list, x)",
  "toJSONString(x) AS CAST(to_json(x) AS VARCHAR)",
  "JSONExtractString(x, name) AS coalesce(json_extract_string(x, name), '')",
  "sumIf(x, c) AS sum(x) FILTER (WHERE c)",
  "countIf(c) AS count(*) FILTER (WHERE c)",
  "avgIf(x, c) AS avg(x) FILTER (WHERE c)",
  "minIf(x, c) AS min(x) FILTER (WHERE c)",
  "anyIf(x, c) AS any_value(x) FILTER (WHERE c)",
  "groupArrayIf(x, c) AS list(x) FILTER (WHERE c)",
  "groupUniqArrayIf(x, c) AS list(DISTINCT x) FILTER (WHERE c)",
  "uniqExactIf(x, c) AS count(DISTINCT x) FILTER (WHERE c)",
  "countDistinctIf(x, c) AS count(DISTINCT x) FILTER (WHERE c)"
];

/** Names that are words of the language here, and the comments and quotes to pass over. */
const PLAIN_NAMES = /--.*|\/\*[\s\S]*?\*\/|'(?:[^']|'')*'|"[^"]*"|\bat\b(?!\s+time\s+zone\b)/gi;

/** The text with a column called `at` in quotes, as this database wants it. */
export const withNamesQuoted = (sql: string): string =>
  sql.replace(PLAIN_NAMES, (word) => (/^at$/i.test(word) ? `"${word}"` : word));

/** What the database must know before it runs a text of {@link fromClickHouse}. */
export const CLICKHOUSE_MACROS = MACROS.map((macro) => `CREATE OR REPLACE MACRO ${macro}`);

export const fromClickHouse = (sql: string): string =>
  SAME.reduce((text, [theirs, ours]) => text.replace(theirs, ours), sql);

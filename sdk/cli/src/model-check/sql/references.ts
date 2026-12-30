/** What some words of a SELECT name: columns, queries in brackets, and fields of the data model. */

import { type Query, readQuery, startsQuery } from "./query.js";
import { isName, isSign, isWord, reaches, type SqlToken } from "./tokens.js";

/** Words of SQL itself that stand where a column could. */
const OF_SQL =
  /^(?:all|and|any|array|as|asc|at|between|by|case|collate|current|current_date|current_timestamp|desc|distinct|else|end|escape|exists|false|filter|first|following|from|grouping|ilike|in|interval|is|last|like|not|null|nulls|on|or|order|over|partition|preceding|precision|range|row|rows|similar|then|time|true|unbounded|using|varying|when|where|with|zone)$/;

/** What the words beside one make of it: a window, `EXTRACT(year FROM …)`, `IGNORE NULLS`, `MAP {…}`, `f(a := 1)`. */
const isOther = (tokens: readonly SqlToken[], at: number): boolean =>
  isWord(tokens[at - 1], "over") ||
  (isWord(tokens[at + 1], "as") && isSign(tokens[at + 2], "(")) ||
  isWord(tokens[at + 1], "nulls") ||
  (isWord(tokens[at - 2], "extract") && isWord(tokens[at + 1], "from")) ||
  ["{", "=>"].some((sign) => isSign(tokens[at + 1], sign)) ||
  (isSign(tokens[at + 1], ":") && isSign(tokens[at + 2], "="));

/** Whether a name stands here that can be a column's, or that of its source. */
export function isReference(tokens: readonly SqlToken[], at: number): boolean {
  const [before, token, after] = [tokens[at - 1], tokens[at], tokens[at + 1]];
  if (!isName(token) || isSign(before, ".") || isSign(after, "(")) return false;
  if (isOther(tokens, at)) return false;
  if (token.kind === "name" || isSign(after, ".")) return true;
  // `CAST(a AS VARCHAR)`, `a::date`; `DATE '2026-01-01'`, `INTERVAL 1 DAY`
  const isType = isWord(before, "as") || isSign(before, "::");
  const isUnit = [before, after].some((each) => each?.kind === "text" || each?.kind === "number");
  return !isType && !isUnit && !OF_SQL.test(token.text);
}

interface Reference {
  /** The column, or its source where `of` is the name of one. */
  name: string;
  of?: string;
  query?: Query;
  /** `{{view.field}}` */
  field?: SqlToken;
}

export function* referencesIn(tokens: readonly SqlToken[]): Generator<Reference> {
  for (let at = 0; at < tokens.length; at++) {
    const token = tokens[at];
    if (token?.kind === "template") yield { name: "", field: token };
    if (isSign(token, "(") && startsQuery(tokens, at + 1)) {
      const end = reaches(tokens, at);
      yield { name: "", query: readQuery(tokens.slice(at + 1, end)) };
      at = end;
    } else if (token && isReference(tokens, at)) {
      const part = isSign(tokens[at + 1], ".") ? tokens[at + 2]?.text : undefined;
      yield part ? { name: part, of: token.text } : { name: token.text };
    }
  }
}

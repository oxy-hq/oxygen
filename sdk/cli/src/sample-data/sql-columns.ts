/** What a column holds that only SQL texts tell of: how they use it, or what the model says. */

import { addUses, isWritten, kindByName, mostVoted, type Uses } from "./column-uses.js";
import { type Column, newColumn } from "./columns.js";
import { ANY_TABLE } from "./words.js";

/** What the data model says about a column of this name, wherever it is. */
export type Declared = (name: string) => Column | undefined;

/** Settles what the column holds: how it is used, what the model says, or its name alone. */
export function settle(column: Column, declared: Declared): Column {
  if (column.declared) return column;
  const voted = mostVoted(column);
  // The words of a `status` are those of what it is the status of.
  const known = ANY_TABLE.test(column.name) ? undefined : declared(column.name);
  // Whatever the model makes of it.
  const written = column.jsonKeys.size ? "text" : isWritten(voted) ? voted : undefined;
  column.kind = written ?? known?.kind ?? voted ?? kindByName(column.name);
  if (known?.kind === column.kind && !column.says && !column.closed) {
    column.says = known.says;
    column.samples = [...known.samples];
  }
  return column;
}

export function columnFrom(name: string, uses: Uses | undefined, declared: Declared): Column {
  const column = newColumn(name);
  if (uses) addUses(column, uses);
  return settle(column, declared);
}

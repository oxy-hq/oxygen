/**
 * The column browser: the kit's fifth primitive (`pages/admin/CLAUDE.md`). A page built
 * on it lays tiers out in a rail (`useRailFocus`), each tier a `ColumnPane`, with a
 * `PathBar` along the bottom. Tenants, Custom apps, Compiles, Internal jobs, OLTP,
 * Airhouse, Catalog and Observability all are.
 */
export { ColumnPane } from "./ColumnPane";

export { PathBar } from "./PathBar";
export type { SelectHow } from "./useColumnKeys";
export { useRailFocus } from "./useRailFocus";

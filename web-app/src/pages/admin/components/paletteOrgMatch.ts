/** The fields the palette matches an org on. */
export interface PaletteOrg {
  name: string;
  slug: string;
}

const rank = (o: PaletteOrg, q: string): number => {
  const name = o.name.toLowerCase();
  const slug = o.slug.toLowerCase();
  if (name === q || slug === q) return 0;
  if (name.startsWith(q) || slug.startsWith(q)) return 1;
  return 2;
};

/**
 * The orgs the palette offers "Act as" for, best match first.
 *
 * Every org result gets its own action, so any of them can be reached. The order is
 * not simply the server's: it matches by substring and orders by name, so "corp" puts
 * "Acme Corp" ahead of "Corp". An exact name or slug comes first, then a name or slug
 * that starts with the query, then the rest in the server's order. Nothing is offered
 * before something is typed.
 */
export function actAsOrder<T extends PaletteOrg>(orgs: readonly T[], query: string): T[] {
  const q = query.trim().toLowerCase();
  if (!q) return [];
  return orgs
    .map((o, i) => ({ o, i, r: rank(o, q) }))
    .sort((a, b) => a.r - b.r || a.i - b.i)
    .map(({ o }) => o);
}

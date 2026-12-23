/**
 * `Promise.allSettled` over `items` with at most `limit` running at once: every item is
 * tried, and each outcome comes back in the order of the items, a failure included.
 */
export async function settleLimited<T, R>(
  items: readonly T[],
  limit: number,
  run: (item: T) => Promise<R>
): Promise<PromiseSettledResult<R>[]> {
  const results: PromiseSettledResult<R>[] = new Array(items.length);
  let next = 0;
  const worker = async () => {
    while (next < items.length) {
      const at = next++;
      const [outcome] = await Promise.allSettled([run(items[at])]);
      results[at] = outcome;
    }
  };
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, worker));
  return results;
}

/** How long the shop wants an order to last once it is here. */
export const COVER_DAYS = 30;
/** The days of sales the demand is read from. */
export const SOLD_OVER_DAYS = 30;

/** What to order of one item: enough for the wait and the cover, in whole packs. */
export function planFor(item) {
  const perDay = item.unitsSold / SOLD_OVER_DAYS;
  const need = perDay * (item.leadTimeDays + COVER_DAYS) + item.safetyStock;
  const short = Math.max(0, need - item.onHand);
  const packs = Math.ceil(short / item.packSize);
  const quantity = packs * item.packSize;
  return { perDay, quantity, cost: quantity * item.unitCost };
}

import { expandStyles, type HeatLayer, regionLayer } from "./heat";

/**
 * Lay a scrolling region out at its full length inside a replayed document and say
 * where it now lies, or `null` when the region is not in this document (the page
 * changed since, or the selector does not parse).
 *
 * It works on the replay iframe's document, so nothing here may test `instanceof
 * HTMLElement`: that class belongs to another window. Setting the styles again is
 * harmless, so a late re-measure can call this again.
 */
export function expandRegion(doc: Document, selector: string): HeatLayer | null {
  let region: Element | null = null;
  try {
    region = doc.querySelector(selector);
  } catch {
    return null;
  }
  if (!region) return null;
  const view = doc.defaultView;
  // Read every box before changing any: growing one changes the boxes inside it.
  const chain: { style: CSSStyleDeclaration; position: string; width: number }[] = [];
  for (let el: Element | null = region; el; el = el.parentElement) {
    const style = (el as HTMLElement).style;
    if (!style) continue;
    const position = view ? view.getComputedStyle(el).position : "";
    chain.push({ style, position, width: el.getBoundingClientRect().width });
  }
  for (const { style, position, width } of chain) {
    for (const [name, value] of Object.entries(expandStyles(position, width))) {
      style.setProperty(name, value, "important");
    }
  }
  return regionLayer(
    region.getBoundingClientRect(),
    { x: view?.scrollX ?? 0, y: view?.scrollY ?? 0 },
    { width: region.scrollWidth, height: region.scrollHeight }
  );
}

/** The lines of the picture: from what changed to its fields, and from a field to its screens. */

import type { Lit } from "../../src/model-check/picture/lit.js";
import type { PictureData, State } from "../../src/model-check/picture/shape.js";

const SVG = "http://www.w3.org/2000/svg";

interface Line {
  from: string;
  to: string;
  path: SVGPathElement;
}

function linksOf({ views }: PictureData): { from: string; to: string; state: State }[] {
  return views.flatMap(({ rows }) =>
    rows.flatMap(({ id, causes, readers, state }) => [
      ...causes.map((from) => ({ from, to: id, state })),
      ...readers.map((to) => ({ from: id, to, state }))
    ])
  );
}

/** From side to side when the cards stand beside each other. */
function across(from: DOMRect, to: DOMRect): string {
  const [x1, y1] = [from.right, from.top + from.height / 2];
  const [x2, y2] = [to.left, to.top + to.height / 2];
  const middle = (x1 + x2) / 2;
  return `M${x1},${y1} C${middle},${y1} ${middle},${y2} ${x2},${y2}`;
}

/** In a bow beside the cards when they stand below each other. */
function beside(from: DOMRect, to: DOMRect): string {
  const [y1, y2] = [from.top + from.height / 2, to.top + to.height / 2];
  const bow = Math.min(34, 10 + Math.abs(y2 - y1) / 24);
  const x = from.left;
  return `M${x},${y1} C${x - bow},${y1 + 12} ${x - bow},${y2 - 12} ${to.left},${y2}`;
}

export class Lines {
  private readonly lines: Line[];
  private readonly ground = document.createElementNS(SVG, "svg");

  constructor(
    private readonly picture: HTMLElement,
    data: PictureData,
    private readonly nodes: ReadonlyMap<string, HTMLElement>
  ) {
    this.ground.setAttribute("class", "lines");
    this.ground.setAttribute("aria-hidden", "true");
    this.lines = linksOf(data).map(({ from, to, state }) => {
      const path = document.createElementNS(SVG, "path");
      path.setAttribute("class", state);
      this.ground.append(path);
      return { from, to, path };
    });
    picture.prepend(this.ground);
  }

  /** Lay them where the cards stand now. */
  draw(): void {
    const { left, top } = this.picture.getBoundingClientRect();
    for (const { from, to, path } of this.lines) {
      const [a, b] = [this.nodes.get(from), this.nodes.get(to)].map((node) => {
        const box = node?.getBoundingClientRect();
        return box && new DOMRect(box.x - left, box.y - top, box.width, box.height);
      });
      if (a && b) path.setAttribute("d", b.left > a.right ? across(a, b) : beside(a, b));
    }
  }

  light(lit: Lit | undefined): void {
    for (const { from, to, path } of this.lines) {
      path.toggleAttribute("data-lit", lit?.has(from) === true && lit.has(to));
    }
  }
}

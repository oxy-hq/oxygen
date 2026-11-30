// @vitest-environment jsdom
import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { breakableName } from "./breakableName";

afterEach(cleanup);

const draw = (name: string) =>
  render(<h3>{breakableName(name)}</h3>).container.querySelector("h3") as HTMLElement;

describe("breakableName", () => {
  it("offers a break after every dot and underscore, and nowhere else", () => {
    const h = draw("labor.cost_pct_of_sales");
    expect(h.textContent).toBe("labor.cost_pct_of_sales");
    expect(h.innerHTML).toBe("labor.<wbr>cost_<wbr>pct_<wbr>of_<wbr>sales");
  });

  it("leaves a name with no separators whole", () => {
    expect(draw("revenue").innerHTML).toBe("revenue");
  });
});

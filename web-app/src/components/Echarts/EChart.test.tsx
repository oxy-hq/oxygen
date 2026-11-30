// @vitest-environment jsdom

import { act, cleanup, render } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import useTheme from "@/stores/useTheme";

/**
 * A canvas cannot follow `var()`, so a chart's colours are read from the tokens when it is
 * made. The host makes it again when the page's mode changes — and pushes the option and
 * binds the events to the new instance — or a chart drawn in light mode keeps light ink
 * on a dark page.
 */

type Fake = {
  theme: { color: string[]; darkMode: boolean };
  setOption: ReturnType<typeof vi.fn>;
  resize: ReturnType<typeof vi.fn>;
  on: ReturnType<typeof vi.fn>;
  off: ReturnType<typeof vi.fn>;
  showLoading: ReturnType<typeof vi.fn>;
  hideLoading: ReturnType<typeof vi.fn>;
  dispose: ReturnType<typeof vi.fn>;
};
const made: Fake[] = [];

vi.mock("echarts", () => ({
  init: (_el: unknown, theme: Fake["theme"]) => {
    const chart: Fake = {
      theme,
      setOption: vi.fn(),
      resize: vi.fn(),
      on: vi.fn(),
      off: vi.fn(),
      showLoading: vi.fn(),
      hideLoading: vi.fn(),
      dispose: vi.fn()
    };
    made.push(chart);
    return chart;
  },
  getInstanceByDom: () => made.at(-1)
}));
// The colour a token resolves to, by the mode the root is in when it is read.
vi.mock("./resolveColor", () => ({
  resolveColor: (name: string) => `${useTheme.getState().theme}:${name}`,
  resolveColorWithAlpha: (name: string) => `${useTheme.getState().theme}:${name}`
}));

const { default: EChart } = await import("./EChart");
const { default: EchartsChart } = await import("./EchartsChart");

beforeEach(() => {
  made.length = 0;
  useTheme.setState({ theme: "light" });
});
afterEach(cleanup);

describe("EChart and the page's mode", () => {
  it("makes the chart in the current mode's colours, and again on a mode change", async () => {
    const option = { series: [] };
    const onEvents = { click: () => {} };
    render(<EChart option={option} onEvents={onEvents} />);
    expect(made).toHaveLength(1);
    expect(made[0]?.theme.color[0]).toBe("light:--chart-cat-1");
    expect(made[0]?.theme.darkMode).toBe(false);

    await act(async () => useTheme.setState({ theme: "dark" }));
    expect(made).toHaveLength(2);
    expect(made[0]?.dispose).toHaveBeenCalled();
    expect(made[1]?.theme.color[0]).toBe("dark:--chart-cat-1");
    expect(made[1]?.theme.darkMode).toBe(true);
    // The new instance draws the option and listens, not only the old one.
    expect(made[1]?.setOption).toHaveBeenCalledWith(option, true);
    expect(made[1]?.on).toHaveBeenCalledWith("click", onEvents.click);
  });
});

describe("EchartsChart (chat and app previews) and the page's mode", () => {
  it("makes the chart again on a mode change and draws the option on the new one", async () => {
    const options = { series: [] };
    render(
      <MemoryRouter>
        <EchartsChart options={options} isLoading={false} />
      </MemoryRouter>
    );
    expect(made).toHaveLength(1);
    await act(async () => useTheme.setState({ theme: "dark" }));
    expect(made).toHaveLength(2);
    expect(made[1]?.theme.color[0]).toBe("dark:--chart-cat-1");
    expect(made[1]?.setOption).toHaveBeenCalledWith(expect.objectContaining({ series: [] }), true);
  });
});

import useTheme from "@/stores/useTheme";

/**
 * Resolve a CSS variable name (e.g. "--primary") to an actual color value
 * that ECharts canvas rendering can use.
 *
 * ECharts renders on <canvas> and cannot interpret CSS functions like
 * `var(...)` or `color-mix(...)`. This helper applies the variable to a
 * temporary DOM element and reads back the computed `rgb(...)` value.
 */
export const resolveColor = (cssVarName: string): string => {
  // Apply the variable to a hidden probe so the browser resolves var(),
  // color-mix(), hex, named colors, etc. into a normalized rgb(...)/rgba(...)
  // string. Reading the raw property value would return whatever literal is
  // in the stylesheet — e.g. `#f5f5f5`, which the digit-only regex below
  // misparses as rgb(5, 5, 5).
  //
  // The probe sits in a scope of its own for the mode the store holds *now*, not in the
  // page's: a chart's option is built during render (a `useMemo` on the mode), before the
  // page's `.dark` reaches the DOM, so reading the page's colours then gave the old mode's.
  // Under `<html>`, outside `<body>`, so a light scope is not under the page's `.dark`.
  const scope = document.createElement("div");
  scope.className =
    useTheme.getState().theme === "dark" ? "design-reference dark" : "design-reference";
  scope.style.display = "none";
  const probe = document.createElement("div");
  probe.style.color = `var(${cssVarName})`;
  scope.appendChild(probe);
  document.documentElement.appendChild(scope);
  const computed = getComputedStyle(probe).color;
  document.documentElement.removeChild(scope);
  const match = computed.match(/[\d.]+/g);
  if (!match || match.length < 3) return computed;
  // A translucent token (`--border-strong` is rgba(0, 0, 0, 0.54)) keeps its alpha: a hex
  // of its channels alone would draw it opaque, a black line where a grey one was meant.
  if (match.length >= 4 && Number(match[3]) < 1) return computed;
  const [r, g, b] = match.map(Number);
  return `#${((1 << 24) | (r << 16) | (g << 8) | b).toString(16).slice(1)}`;
};

/**
 * Resolve a CSS variable with an alpha modifier.
 * Returns an `rgba(...)` string suitable for ECharts.
 */
export const resolveColorWithAlpha = (cssVarName: string, alpha: number): string => {
  const hex = resolveColor(cssVarName);
  const match = hex.match(/^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i);
  if (!match) return hex;
  const [, r, g, b] = match.map((v, i) => (i === 0 ? v : parseInt(v, 16)));
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
};

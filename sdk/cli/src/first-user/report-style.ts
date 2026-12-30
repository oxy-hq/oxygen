/**
 * How the report looks: the design system's own values (`sdk/typescript`,
 * `src/theme`), written out, because the report is one file that is opened
 * without anything beside it.
 */
export const REPORT_STYLE = `
:root {
  color-scheme: light dark;
  --background: light-dark(#f6f6f7, #0a0a0a);
  --card: light-dark(#ffffff, #1a1a1a);
  --foreground: light-dark(#18181b, #ededed);
  --muted-foreground: light-dark(#5a5a60, #aaaab3);
  --border-subtle: light-dark(rgba(0, 0, 0, 0.12), rgba(255, 255, 255, 0.14));
  --brand: light-dark(#3550ff, #445dff);
  --link: light-dark(#2a40cc, #8696ff);
  --mark: #eb3c3e;
}
* { box-sizing: border-box; margin: 0; }
body {
  background: var(--background);
  color: var(--foreground);
  font: 400 0.8125rem/1.45 -apple-system, BlinkMacSystemFont, "Inter", system-ui, sans-serif;
}
main { max-width: 86rem; margin: 0 auto; padding: 32px 24px 48px; overflow-wrap: anywhere; }
h1 { font-size: 1.5rem; line-height: 1.25; font-weight: 600; text-wrap: balance; }
h2 { font-size: 1rem; line-height: 1.35; font-weight: 600; text-wrap: balance; }
h3 { font-size: 0.875rem; font-weight: 500; }
a { color: var(--link); text-underline-offset: 2px; }
svg { display: block; width: 100%; height: auto; background: #fff; }
:focus-visible { outline: 2px solid var(--brand); outline-offset: 1px; }
.muted { color: var(--muted-foreground); }
.eyebrow {
  margin-bottom: 4px;
  color: var(--muted-foreground);
  font-size: 0.75rem;
  font-weight: 600;
  letter-spacing: 0.06em;
  text-transform: uppercase;
}
header { display: grid; gap: 6px; margin-bottom: 24px; font-size: 0.875rem; }
.unchecked { border-left: 3px solid var(--mark); padding-left: 10px; font-weight: 500; }

.point, .run, .broken li { background: var(--card); border: 1px solid var(--border-subtle); }
.broken { padding: 0; list-style: none; }
.broken li { margin-bottom: 8px; border-left: 3px solid var(--mark); padding: 10px 14px; }
.points {
  display: grid;
  gap: 16px;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 21rem), 1fr));
}
.point { max-width: 44rem; padding-bottom: 14px; }
.point > :not(.shots) { padding: 12px 16px 0; }
.shots > a { display: block; border-bottom: 1px solid var(--border-subtle); }
.mark { fill: none; stroke: var(--mark); stroke-width: 2.5; vector-effect: non-scaling-stroke; }
.mark.rough { stroke-dasharray: 6 4; }
.next { fill: rgba(53, 80, 255, 0.25); stroke: var(--brand); stroke-width: 2.5; }
.point h2 { display: grid; grid-template-columns: auto 1fr; align-items: start; gap: 10px; }
.number { width: 22px; background: var(--brand); color: #fff; font-size: 0.8125rem; line-height: 22px; text-align: center; }
.words { font-size: 0.875rem; }

.section { margin: 40px 0 12px; }
.runs { display: flex; flex-wrap: wrap; gap: 16px; align-items: flex-start; }
.run { min-width: min(100%, 15rem); }
.film { display: flex; overflow-x: auto; scroll-snap-type: x mandatory; }
.film figure { flex: 0 0 100%; scroll-snap-align: start; scroll-margin-top: 16px; }
figcaption, .told { padding: 10px 12px; border-top: 1px solid var(--border-subtle); }
.play {
  float: right;
  margin-left: 12px;
  padding: 8px 14px;
  border: 0;
  background: var(--brand);
  color: #fff;
  font: inherit;
  cursor: pointer;
}

.folds { margin-top: 40px; }
summary { padding: 12px 0; font-size: 0.875rem; font-weight: 500; cursor: pointer; }
details { border-top: 1px solid var(--border-subtle); }
details ul { display: grid; gap: 10px; padding: 0 0 14px 16px; list-style: none; }
footer { margin-top: 24px; font-size: 0.75rem; }

@media (max-width: 40rem) {
  main { padding: 20px 16px 32px; }
  .run { flex: 1 1 100% !important; }
}
`;

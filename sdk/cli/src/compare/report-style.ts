/**
 * How the report looks: the platform's design system (`sdk/typescript`, theme
 * tokens), written out, because the report is one file that asks for no other.
 */

export const STYLE = `
:root {
  color-scheme: light dark;
  --background: light-dark(#f6f6f7, #0a0a0a); --card: light-dark(#fff, #1a1a1a);
  --foreground: light-dark(#18181b, #ededed); --soft: light-dark(#5a5a60, #aaaab3);
  --line: light-dark(rgba(0, 0, 0, .1), rgba(255, 255, 255, .12));
  --brand: light-dark(#3550ff, #8696ff); --selected: light-dark(#e4e7fb, #262a42);
  --warn: light-dark(#865108, #eab308);
}
* { box-sizing: border-box; margin: 0; }
body {
  height: 100vh; display: flex; flex-direction: column;
  background: var(--background); color: var(--foreground);
  font: 400 13px/1.4 -apple-system, BlinkMacSystemFont, "Inter", system-ui, "Segoe UI", Roboto, sans-serif;
}
button { font: inherit; color: inherit; background: none; border: 0; cursor: pointer; }
button:hover { background: var(--selected); }
:focus-visible { outline: 2px solid var(--brand); outline-offset: -2px; }
h1, h2, h3 { font-size: 14px; font-weight: 600; }

header { display: flex; flex-wrap: wrap; gap: 4px 16px; align-items: baseline; padding: 12px 16px; background: var(--card); }
header p { color: var(--soft); }
header .trouble { flex-basis: 100%; color: var(--warn); }
.switches { display: flex; gap: 4px; padding: 0 12px; overflow-x: auto; background: var(--card); border-bottom: 1px solid var(--line); }
.switches button { min-height: 40px; padding: 0 8px; white-space: nowrap; color: var(--soft); border-bottom: 2px solid transparent; }
.switches button[aria-pressed=true] { color: var(--foreground); border-color: var(--brand); }
.switches small { margin-left: 6px; font-variant-numeric: tabular-nums; }

main { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(0, 1fr) 360px; }
.stage { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
.pair { display: grid; grid-template-columns: 1fr 1fr; gap: 1px; background: linear-gradient(var(--line), var(--line)) center / 1px 100% no-repeat; }
.pair > * { min-width: 0; }
.pair h3 { padding: 6px 16px; }
.pair h3 span { font-weight: 400; color: var(--soft); }
.close { border-bottom: 1px solid var(--line); }
.close div { height: 150px; overflow: hidden; }
.whole { flex: 1; min-height: 0; overflow: auto; align-items: start; }
.picture { position: relative; width: 100%; margin: 0 auto; }
.picture img { display: block; width: 100%; height: auto; }
.mark { position: absolute; padding: 0; outline: 1.5px solid #3550ff; background: rgba(53, 80, 255, .16); }
.mark.picked { outline: 3px solid #3550ff; outline-offset: 3px; background: none; }
.none { padding: 64px 16px; text-align: center; color: var(--soft); }

.list { overflow: auto; background: var(--card); border-left: 1px solid var(--line); padding-bottom: 32px; }
.list section { padding: 8px 0; border-bottom: 1px solid var(--line); }
.list h2 { padding: 4px 16px; overflow-wrap: anywhere; }
.list p { padding: 0 16px 4px; color: var(--soft); }
.list .trouble { padding-top: 8px; color: var(--warn); }
.list button { display: flex; flex-wrap: wrap; gap: 0 12px; justify-content: space-between; width: 100%; min-height: 32px; padding: 6px 16px; text-align: left; }
.list button[aria-pressed=true] { background: var(--selected); box-shadow: inset 3px 0 var(--brand); }
.list button b { font-weight: 400; font-variant-numeric: tabular-nums; overflow-wrap: anywhere; }
.list summary { padding: 6px 16px; color: var(--brand); cursor: pointer; }

@media (max-width: 900px) {
  body { height: auto; }
  main { display: block; }
  .whole { max-height: 70vh; }
  .list { border-left: 0; }
  .list button { min-height: 44px; }
}
`;

/**
 * How the picture looks: the platform's design system (`sdk/typescript`, theme
 * tokens), written out, because the picture is one file that asks for no other.
 */

const LIGHT = `
  color-scheme: light;
  --background: #f6f6f7; --card: #fff; --foreground: #18181b; --dim: #444448; --soft: #5a5a60;
  --line: rgba(0, 0, 0, .1); --hover: rgba(0, 0, 0, .04); --ring: #5a5a60;
  --fails: #d1292c; --moved: #b27a04; --new: #3550ff;
  --fails-ground: rgba(235, 60, 62, .1); --moved-ground: rgba(234, 179, 8, .18); --new-ground: rgba(53, 80, 255, .1);
  --fails-text: #b41f22; --moved-text: #7a4a06; --new-text: #2a40cc;
  --was: #b41f22; --now: #17703a;`;

const DARK = `
  color-scheme: dark;
  --background: #0a0a0a; --card: #1a1a1a; --foreground: #ededed; --dim: #babac5; --soft: #aaaab3;
  --line: rgba(255, 255, 255, .12); --hover: rgba(255, 255, 255, .05); --ring: #aaaab3;
  --fails: #ff5c5e; --moved: #eab308; --new: #7d8fff;
  --fails-ground: rgba(255, 92, 94, .16); --moved-ground: rgba(234, 179, 8, .14); --new-ground: rgba(125, 143, 255, .16);
  --fails-text: #ff8f90; --moved-text: #f0c33c; --new-text: #a0aeff;
  --was: #ff8f90; --now: #62cf8b;`;

export const STYLE = `
:root {${LIGHT} }
@media (prefers-color-scheme: dark) { :root:not([data-theme=light]) {${DARK} } }
:root[data-theme=dark] {${DARK} }
* { box-sizing: border-box; margin: 0; }
body {
  min-height: 100vh; background: var(--background); color: var(--foreground);
  font: 400 13px/1.4 -apple-system, BlinkMacSystemFont, "Inter", system-ui, "Segoe UI", Roboto, sans-serif;
}
button { font: inherit; color: inherit; text-align: left; background: none; border: 0; border-radius: 0; cursor: pointer; }
:focus-visible { outline: 2px solid var(--ring); outline-offset: -2px; }
code { font: 400 12px/1.5 ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; }

.top { display: flex; align-items: flex-start; gap: 24px; padding: 28px 40px 0; }
.top > div { flex: 1; min-width: 0; }
h1 { font-size: 24px; line-height: 1.25; font-weight: 600; text-wrap: balance; }
.top p { margin-top: 4px; color: var(--soft); }
.lights { flex: none; width: 32px; height: 32px; }
.lights::before { content: ""; display: block; width: 14px; height: 14px; margin: auto; border: 1.5px solid currentColor; border-radius: 50%; background: linear-gradient(90deg, currentColor 50%, transparent 50%); }
.lights:hover { background: var(--hover); }

.picture { position: relative; display: grid; grid-template-columns: minmax(0, 11fr) minmax(0, 9fr) minmax(0, 13fr); column-gap: 88px; align-items: center; padding: 24px 40px 32px; }
.picture.no-cause { grid-template-columns: minmax(0, 9fr) minmax(0, 11fr); max-width: 1120px; }
.column { position: relative; z-index: 1; display: flex; flex-direction: column; gap: 16px; align-self: stretch; justify-content: center; }
.lines { position: absolute; inset: 0; width: 100%; height: 100%; pointer-events: none; }
.lines path { fill: none; stroke-width: 1.5; opacity: .42; transition: opacity .15s; }
.lines .fails { stroke: var(--fails); }
.lines .moved { stroke: var(--moved); }
.lines .new { stroke: var(--new); }

.card { background: var(--card); border: 1px solid var(--line); }
.card > h2 { padding: 10px 14px 6px; font-size: 13px; font-weight: 600; overflow-wrap: anywhere; }
.view > h2 { font: 400 12px/1.4 ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; color: var(--soft); }
.row { display: block; width: 100%; min-height: 32px; padding: 6px 14px; border-top: 1px solid var(--line); }
.row:hover { background: var(--hover); }

.cause { display: block; width: 100%; padding: 12px 14px; border-right: 3px solid var(--moved); }
.cause:hover { background: var(--card); border-color: var(--line); border-right-color: var(--moved); }
.cause strong { display: block; font-weight: 600; overflow-wrap: anywhere; }
.cause strong span { font-weight: 400; color: var(--soft); }
.piece { display: grid; grid-template-columns: 14px minmax(0, 1fr); margin-top: 8px; }
.piece b { grid-column: 1 / -1; font-size: 12px; font-weight: 500; color: var(--dim); }
.piece code { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.piece .was { color: var(--was); }
.piece .now { color: var(--now); }

.field { display: flex; flex-wrap: wrap; gap: 2px 10px; border-left: 3px solid var(--state); }
.field code { overflow-wrap: anywhere; font-size: 12.5px; }
.field small { flex-basis: 100%; font-size: 12px; color: var(--state-text); }
.fails { --state: var(--fails); --state-text: var(--fails-text); --state-ground: var(--fails-ground); }
.moved { --state: var(--moved); --state-text: var(--moved-text); --state-ground: var(--moved-ground); }
.new { --state: var(--new); --state-text: var(--new-text); --state-ground: var(--new-ground); }

.app > h2 { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 4px 12px; padding: 0; }
.app > h2 button { flex: 1; padding: 10px 14px 8px; font-weight: 600; font-size: 14px; }
.tag { padding: 2px 8px; font-size: 12px; font-weight: 400; color: var(--state-text); background: var(--state-ground); }
.app > h2 .tag { margin-right: 14px; }
.screen { display: flex; gap: 12px; justify-content: space-between; align-items: baseline; border-left: 3px solid var(--state, transparent); }
.screen span { min-width: 0; overflow-wrap: anywhere; }
.screen code { flex: none; max-width: 60%; font-size: 11px; color: var(--soft); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

.key { display: flex; flex-wrap: wrap; gap: 6px 16px; margin-top: 10px; font-size: 12px; color: var(--dim); }
.key span::before { content: ""; display: inline-block; width: 14px; height: 3px; margin-right: 6px; vertical-align: 3px; background: var(--state); }

[data-picked] .node:not([data-lit]) { opacity: .26; }
[data-picked] .lines path:not([data-lit]) { opacity: .05; }
[data-picked] .lines path[data-lit] { opacity: 1; stroke-width: 2; }
.node { transition: opacity .15s; }

@media (max-width: 760px) {
  .top { padding: 20px 16px 0 16px; gap: 8px; }
  h1 { font-size: 20px; }
  .picture, .picture.no-cause { grid-template-columns: minmax(0, 1fr); row-gap: 28px; padding: 20px 16px 24px 44px; }
  .cause { border-right-width: 1px; border-right-color: var(--line); border-left: 3px solid var(--moved); }
  .screen { flex-wrap: wrap; gap: 0 12px; }
  .screen code { max-width: 100%; }
  .row, .app > h2 button { min-height: 44px; align-content: center; }
  .lines path { opacity: .16; }
}
@media (prefers-reduced-motion: reduce) { .node, .lines path { transition: none; } }
`;

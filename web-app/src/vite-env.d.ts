/// <reference types="vite/client" />
// The `dist/esm/*` subpaths (prism-light, styles/prism) are ambient `declare module`s in this
// package; nothing imports its bare entry any more, so load them explicitly.
/// <reference types="react-syntax-highlighter" />

// Build identifier injected via `define` in vite.config.ts; the same value is
// emitted to /version.json for deploy detection (src/hooks/useVersionCheck.ts).
declare const __APP_VERSION__: string;

// The per-language refractor grammars `react-syntax-highlighter` ships (used by
// src/components/Code/PrismLight.tsx); @types has no declarations for them.
declare module "react-syntax-highlighter/dist/esm/languages/prism/*" {
  const grammar: unknown;
  export default grammar;
}

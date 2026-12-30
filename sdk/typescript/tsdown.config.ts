import { defineConfig, type Rolldown } from "tsdown";

/** A declaration file or its source map: all the `.d.cts` pass may write. */
const DECLARATION = /\.d\.[cm]?ts(\.map)?$/;

/**
 * Drops the JavaScript of tsdown's `.d.cts` pass. For `format: "cjs"` with `dts`, tsdown runs a
 * second build in ESM format for the declarations and asks rolldown-plugin-dts to emit nothing
 * else (`dtsOnly`). The workspace pins that plugin to 0.27 (`pnpm-workspace.yaml`, for TypeScript
 * 7), which knows the flag only as `emitDtsOnly`, so the pass also wrote its ESM JavaScript under
 * the `.cjs` names: every entry the CommonJS pass had written was replaced, and `require()` of the
 * package threw "Cannot use import statement outside a module" (2.35.0 shipped that way). With a
 * plugin that reads `dtsOnly`, there is nothing left here to drop. `scripts/check-dist.mjs`
 * checks the result after every build.
 */
const declarationsOnly: Rolldown.Plugin = {
  name: "oxy:cjs-declarations-only",
  generateBundle(_options, bundle) {
    for (const fileName of Object.keys(bundle))
      if (!DECLARATION.test(fileName)) delete bundle[fileName];
  }
};

export default defineConfig({
  // Multi-entry: shared modules (the OxyAppProvider context, logger, …)
  // land in a common chunk so `@oxy-hq/sdk` and `@oxy-hq/sdk/shell` see the
  // SAME React context instance. Do not duplicate custom-app code into
  // the shell entry. `src/email.ts` is a separate subpath entry
  // (`@oxy-hq/sdk/email`) keeping the preact email renderer out of the main
  // bundle — see src/email.ts.
  entry: {
    index: "src/index.ts",
    shell: "src/shell/index.ts",
    email: "src/email.ts",
    // `@oxy-hq/sdk/ops` — reach applied inside a function. Pure TS, no
    // React, no isolate-hostile builtins; its own entry so a bundle that
    // only needs the browser half never carries it.
    ops: "src/ops/index.ts",
    // `@oxy-hq/sdk/testing` — a typed test context for a function's unit
    // tests. Pure TS, no React; its own entry so a test's value import never
    // pulls in the root entry, and a function bundle never carries it.
    testing: "src/testing/index.ts",
    // `@oxy-hq/sdk/manifest` — the `oxy-app.json` contract: types, the
    // generated JSON Schema, the name rules and the validator. Pure TS, no
    // React; its own entry so `oxyc` and the Vite plugin take it alone.
    manifest: "src/manifest.ts",
    // `@oxy-hq/sdk/mail` — `mailFromRequest` and the mail types for a function that
    // takes inbound mail. Pure TS, no React, nothing that touches `process` or the DOM
    // at load; its own entry because the root pulls React into the isolate, which is
    // not Node. `src/mail/index.test.ts` bundles it and holds that line.
    mail: "src/mail/index.ts",
    // `@oxy-hq/sdk/decision` — the types a decision module
    // (`functions/<name>.decision.ts`) is written against, and
    // `DecisionRowError`. Pure TS, no React; its own entry so a module bundled
    // for the decision isolate carries nothing else.
    decision: "src/decision/index.ts",
    // `@oxy-hq/sdk/theme` — the theme's optional runtime half (the mode
    // attribute and .dark class, the preview gate, the pre-paint script).
    // Pure TS, no React; its own entry so a vite.config can import it alone.
    theme: "src/theme/index.ts",
    // `@oxy-hq/sdk/theme-guard` — `checkThemeCss` alone, for a Node tool (`oxyc`
    // runs it on an app's built CSS for the design-system promote check). Pure
    // TS, no React, no DOM, and none of the rest of `@oxy-hq/sdk/testing`.
    "theme-guard": "src/theme-guard.ts",
    // `@oxy-hq/sdk/events` — `onEvent` and `NonRetryableError` for an event
    // listener function. Pure TS, no React; its own entry so a listener
    // bundle carries nothing else.
    events: "src/events/index.ts",
    // `@oxy-hq/sdk/apps` — `AppCallError` and `isAppCallError` for a function
    // that calls another app. Pure TS, no React.
    apps: "src/apps/index.ts",
    // `@oxy-hq/sdk/pipelines` — `definePipelineSource` for a pipeline source
    // function. Pure TS, no React, no timers or `TextEncoder`.
    pipelines: "src/pipelines/index.ts",
    // `@oxy-hq/sdk/sources` — `restSource`, `githubSource`, `slackSource`:
    // ready-made handlers for `definePipelineSource`. Pure TS, no React, no
    // timers, `URL` or `TextEncoder`.
    sources: "src/sources/index.ts",
    // `@oxy-hq/sdk/ui` — the desk UI: the gallery's components, the recipes
    // (`ui`), tones and icons. React; its styles are `ui.css` (built below),
    // so an app that never imports the entry carries none of it.
    ui: "src/ui/index.ts",
    // `@oxy-hq/sdk/format` — money, percent, date and count formatters,
    // plural and list words, relative time, CSV. Pure TS, no React, no DOM:
    // a Function imports it as readily as a screen.
    format: "src/format/index.ts"
  },
  format: ["cjs", "esm"],
  dts: true,
  inputOptions: (options, _format, { cjsDts }) =>
    cjsDts ? { ...options, plugins: [options.plugins, declarationsOnly] } : options,
  css: {
    splitting: false
  },
  sourcemap: true,
  clean: true,
  treeshake: true,
  minify: false,
  // `echarts` is an OPTIONAL peer — the dock's charts use it when the host
  // app has it, else fall back to SVG. Keep it external so the dynamic
  // import stays a runtime lookup instead of being bundled. The email
  // renderer (preact) + React stay external too (peerDependencies).
  external: [
    "@duckdb/duckdb-wasm",
    "@radix-ui/react-tooltip",
    "echarts",
    "preact",
    "preact/jsx-runtime",
    "preact-render-to-string",
    "react",
    "react/jsx-runtime",
    "react-dom"
  ],
  // shell.css and motion.css (which shell.css imports) are copied via `onSuccess`, which runs once after the whole
  // build finishes (both format passes) and also fires under `--watch`, so
  // dev/build:watch emit it too. The `copy` option can't be used here: it
  // raced the second format pass's clean and the file intermittently
  // vanished from dist. theme.css is generated by scripts/build-theme.mjs;
  // this only copies it. It self-hosts no fonts (the reference app's system
  // face), so there is no theme-fonts.css or fonts/ to carry beside it.
  //
  // ui.css is built, not copied: scripts/build-ui-css.mjs concatenates
  // src/ui/base.css and each group's CSS into one `@layer oxy-ui` block, and
  // copies src/ui/tailwind.css beside it.
  onSuccess:
    "cp src/shell/shell.css dist/shell.css && cp src/motion/motion.css dist/motion.css" +
    " && cp src/theme/theme.css dist/theme.css && node scripts/build-ui-css.mjs",
  outDir: "dist",
  banner: {
    js: "// @oxy/sdk - TypeScript SDK for Oxy data platform"
  },
  target: false,
  transform: {
    define: {
      "import.meta": "{}"
    }
  }
});

import oxyApp from "@oxy-hq/vite-plugin";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

/**
 * A catalog app: one build every installing org serves under its own base path, so
 * the URLs a script or stylesheet builds must not be the publisher's baked base. A
 * script names an asset from `window.__OXY_APP__.basePath` at run time; a stylesheet
 * names its `url()`s relative to itself. The document keeps the baked base, which the
 * server rewrites per install.
 *
 * This is `oxyApp({ catalog: true })` (`catalogBuiltUrl`, sdk/vite-plugin/src/index.ts),
 * which no published plugin carries yet (0.4.0 predates it): move to the option, and
 * drop this, once one does.
 */
function catalogBuiltUrl(
  filename: string,
  { hostType }: { hostType: "js" | "css" | "html" }
): { runtime: string } | { relative: true } | undefined {
  if (hostType === "js") return { runtime: `window.__OXY_APP__.basePath+${JSON.stringify(filename)}` };
  if (hostType === "css") return { relative: true };
  return undefined;
}

export default defineConfig({
  plugins: [react(), tailwindcss(), oxyApp()],
  build: { outDir: "out", emptyOutDir: true },
  experimental: { renderBuiltUrl: catalogBuiltUrl }
});

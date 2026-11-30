import path from "node:path";
import { defineConfig } from "vitest/config";
import { phosphorWeightsPrebundle } from "./vite-plugins/phosphorWeights";

// `@phosphor-icons/react`'s root entry is a barrel of ~4,500 modules (one `csr`, one `ssr`
// and one `defs` file per glyph), and ~700 files in `src/` import from it. Left external,
// Vitest has Node load all of them again in every test file's fresh module graph, which
// doubled the suite on CI (`Run Vitest unit suite` ~470s -> ~820-880s when the design
// system replaced lucide-react, #4478) and pushed the job past its 15-minute timeout.
// Pre-bundled, it is one module per test file. The dev server pre-bundles it the same way
// (`optimizeDeps` in vite.config.ts), with the same weight-dropping plugin, so a test
// renders the glyphs a page does.
const phosphorPrebundle = {
  enabled: true,
  include: ["@phosphor-icons/react"],
  rolldownOptions: { plugins: [phosphorWeightsPrebundle()] }
};

export default defineConfig({
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "src")
    }
  },
  test: {
    environment: "node",
    include: [
      "src/**/*.test.ts",
      "src/**/*.test.tsx",
      "tests/agentic/runner/**/*.test.ts",
      "tests/showcase/**/*.test.ts",
      // Build tooling whose output ships in every binary — see
      // vite-plugins/precompress.ts.
      "vite-plugins/**/*.test.ts"
    ],
    setupFiles: ["src/test-setup.ts"],
    // `client` serves the jsdom test files, `ssr` the node ones.
    deps: { optimizer: { client: phosphorPrebundle, ssr: phosphorPrebundle } }
  }
});

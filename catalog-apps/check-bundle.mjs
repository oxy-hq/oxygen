// Run after an app's build, from the repo root: `node catalog-apps/check-bundle.mjs <app dir>/`.
//
// The bundle `oxyc publish` uploads is the build output (`out/`), not the app directory. Each
// migrations dir the manifest declares must be in it (a Vite app keeps them under `public/`,
// which the build copies), or the server refuses the publish for an empty migrations dir.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const dir = process.argv[2];
const manifest = JSON.parse(readFileSync(join(dir, "oxy-app.json"), "utf8"));
const outDir = manifest.build?.outDir ?? "out";
let failed = false;
for (const key of ["migrations", "airhouseMigrations"]) {
  const declared = manifest[key]?.dir;
  if (!declared) continue;
  const at = join(dir, outDir, declared);
  const sql = existsSync(at)
    ? readdirSync(at, { recursive: true }).filter((f) => String(f).endsWith(".sql"))
    : [];
  if (sql.length === 0) {
    console.error(`::error::${at} has no .sql: keep ${key}.dir under public/ so the build copies it`);
    failed = true;
  } else {
    console.log(`${at}: ${sql.length} migration(s)`);
  }
}
process.exit(failed ? 1 : 0);

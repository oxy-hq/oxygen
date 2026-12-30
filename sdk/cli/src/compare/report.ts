/**
 * The report of a comparison: one HTML file that has everything in it, so it
 * can be attached to a pull request and opened by anybody.
 */

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { PAGE_SCRIPTS } from "../generated/page-scripts.js";
import { inScript } from "../local-app/serve.js";
import { ensureDir, slugifyForPath } from "../util/paths.js";
import { STYLE } from "./report-style.js";
import type { ReportData } from "./shapes.js";

/** The page may show what is in it, and ask for nothing. */
const RULES =
  "default-src 'none'; img-src data:; style-src 'unsafe-inline'; script-src 'unsafe-inline'";

const escaped = (text: string): string =>
  text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll('"', "&quot;");

export const reportPage = (data: ReportData): string => `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="${RULES}">
<title>${escaped(`${data.app}: ${data.versions.join(" → ")}`)}</title>
<style>${STYLE}</style>
</head>
<body>
<script type="application/json" id="found">${inScript(data)}</script>
<script>${PAGE_SCRIPTS["compare-report"]}</script>
</body>
</html>
`;

/** Write the report into `folder`, under a name that says what it compares. */
export function writeReport(data: ReportData, folder: string, name: string): string {
  const file = join(ensureDir(folder), `${slugifyForPath(name)}.html`);
  writeFileSync(file, reportPage(data));
  return file;
}

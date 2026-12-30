/**
 * The picture of a check: one HTML file that has everything in it, so it can be
 * attached to a pull request and opened by anybody.
 */

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { PAGE_SCRIPTS } from "../../generated/page-scripts.js";
import { inScript } from "../../local-app/serve.js";
import { ensureDir, oxycCacheDir, slugifyForPath } from "../../util/paths.js";
import type { PictureData } from "./shape.js";
import { STYLE } from "./style.js";

/** The page may show what is in it, and ask for nothing. */
const RULES = "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'";

const escaped = (text: string): string =>
  text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll('"', "&quot;");

export const picturePage = (data: PictureData): string => `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="${RULES}">
<title>${escaped(data.title)}</title>
<style>${STYLE}</style>
</head>
<body>
<script type="application/json" id="found">${inScript(data)}</script>
<script>${PAGE_SCRIPTS["model-picture"]}</script>
</body>
</html>
`;

/** Write the picture into a folder of this repository's own; the last one is written over. */
export function writePicture(data: PictureData, top: string): string {
  const folder = ensureDir(join(oxycCacheDir(), "model-check"));
  const file = join(folder, `${slugifyForPath(top)}.html`);
  writeFileSync(file, picturePage(data));
  return file;
}

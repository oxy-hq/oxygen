/**
 * The shared packages of a repository that an app is built with: `packages/kit`
 * beside `apps/store`. They ship inside the app, so what is true of the app's
 * folder alone is not the whole of it.
 */

import { existsSync, readFileSync, realpathSync } from "node:fs";
import { join, relative, sep } from "node:path";

/** A dependency that is another folder of the repository. */
const LOCAL = /^(?:workspace|link|file):/;

function localDependencies(dir: string): string[] {
  try {
    const { dependencies, devDependencies, peerDependencies } = JSON.parse(
      readFileSync(join(dir, "package.json"), "utf8")
    ) as Record<string, Record<string, string> | undefined>;
    const all = { ...peerDependencies, ...devDependencies, ...dependencies };
    return Object.keys(all).filter((name) => LOCAL.test(String(all[name])));
  } catch {
    return [];
  }
}

/** Their folders, relative to `root`, those of the packages they use too. Read once installed. */
export function sharedPackages(root: string, dir: string): string[] {
  const top = realpathSync(root);
  const found = new Set<string>();
  const waiting = [join(top, dir)];
  for (let at = waiting.pop(); at !== undefined; at = waiting.pop()) {
    for (const name of localDependencies(at)) {
      const link = join(at, "node_modules", name);
      if (!existsSync(link)) continue;
      const folder = realpathSync(link);
      const path = relative(top, folder);
      const inside = folder.startsWith(top + sep) && !path.split(sep).includes("node_modules");
      if (!inside || path === dir || found.has(path)) continue;
      found.add(path);
      waiting.push(folder);
    }
  }
  return [...found].sort();
}

/** The custom apps of a repository, and the files each one is made of. */

import { posix } from "node:path";
import { declaredFunctions, functionEntry, type PublishManifest } from "../../publish/manifest.js";
import { isInside, jsonAt, type Resolver, type SourceFiles } from "../run/resolve.js";

export interface AppFiles {
  /** Its folder, from the top of the repository. */
  dir: string;
  name: string;
  slug: string;
  org?: string;
  /** Every file its pages and its functions are built from, sorted: sources, and JSON. */
  paths: string[];
  /** Its other sources: no import was found to lead to them. */
  aside: string[];
}

const NOT_AN_APP = /(?:^|\/)(?:node_modules|dist|template|templates|fixtures)\//;
/** Where an older app keeps its manifest. */
const IN_PUBLIC = /(?<=^|\/)public\/(?=[^/]+$)/;

/** Whether an app lies in this very folder: it has a package, or a page that starts it. */
const hasApp = (files: SourceFiles, dir: string): boolean =>
  files.has(posix.join(dir, "package.json")) ||
  scriptsOf(files, posix.join(dir, "index.html")).length > 0;

/** The apps, by the path of their folder. */
export function appsIn(files: SourceFiles, resolver: Resolver): AppFiles[] {
  const manifests = files
    .paths()
    .filter((path) => posix.basename(path) === "oxy-app.json" && !NOT_AN_APP.test(path));
  return manifests.flatMap((path) => {
    const own = hasApp(files, posix.dirname(path)) ? path : path.replace(IN_PUBLIC, "");
    // Of two, the one in the folder itself counts.
    if (own !== path && files.has(own)) return [];
    const dir = posix.dirname(own);
    const manifest = (jsonAt(files, path) ?? {}) as PublishManifest;
    const known = manifest.slug || posix.basename(dir);
    const sources = filesIn(files, dir, SOURCE);
    const paths = reachable(files, resolver, startsOf(files, dir, manifest, sources));
    // A folder that nothing is taken from is something else: a script, a server to try the app with.
    const partOf = (each: string): string | undefined => posix.relative(dir, each).split("/")[0];
    const parts = new Set(paths.map(partOf));
    const aside = sources.filter((each) => !paths.includes(each) && parts.has(partOf(each)));
    const name = manifest.name || known;
    return [{ dir, name, slug: known, org: manifest.orgSlug, paths, aside }];
  });
}

const SCRIPT = /<script\b[^>]*\bsrc\s*=\s*["']([^"'?#]+)/g;
const SOURCE = /(?<!\.(?:d|test|spec))\.[mc]?[jt]sx?$/;
const NOT_BUILT = /\/(?:node_modules|dist|build|out|public|coverage|__tests__|tests?)\//;

/** The files of an app with such an ending, but for those of tools and tests. */
const filesIn = (files: SourceFiles, dir: string, ending: RegExp): string[] =>
  files
    .paths()
    .filter((path) => isInside(path, dir) && ending.test(path))
    .filter((path) => !NOT_BUILT.test(`/${posix.relative(dir, path)}`));

/** The scripts of a page, where they lie among the sources. */
function scriptsOf(files: SourceFiles, page: string): string[] {
  return [...(files.read(page) ?? "").matchAll(SCRIPT)].flatMap(([, address = ""]) => {
    const parts = address.split("/").filter((part) => part !== "" && part !== ".");
    // An address begins with where the app is served, which no folder is named after.
    const places = parts.map((_, from) => posix.join(posix.dirname(page), ...parts.slice(from)));
    return places.find(files.has) ?? [];
  });
}

const depthOf = (path: string): number => path.split("/").length;

/** Where the app starts: the scripts of its pages, and its server functions. */
function startsOf(
  files: SourceFiles,
  dir: string,
  manifest: PublishManifest,
  sources: string[]
): string[] {
  const pages = filesIn(files, dir, /\.html$/);
  // A page deeper down than the app's own is a drawing or a trial.
  const depth = Math.min(...pages.map(depthOf));
  const scripts = pages
    .filter((path) => depthOf(path) === depth)
    .flatMap((page) => scriptsOf(files, page));
  const named = declaredFunctions(manifest).map((name) => functionEntry(manifest, name));
  const declared = new Set(named.map((entry) => posix.join(dir, entry)));
  const functions = sources.filter(
    (path) => posix.dirname(path) === posix.join(dir, "functions") || declared.has(path)
  );
  // Of an app that starts in a way of its own, all that it has may run.
  return scripts.length > 0 ? [...scripts, ...functions] : sources;
}

const IMPORT = /(?:\bfrom|\bimport|\bimport\s*\(|\brequire\s*\()\s*["']([^"'\n]+)["']/g;

/** The files `starts` lead to, through their imports. */
function reachable(files: SourceFiles, resolver: Resolver, starts: string[]): string[] {
  const seen = new Set(starts);
  // A set takes new items while it is gone through.
  for (const path of seen) {
    for (const [, source = ""] of (files.read(path) ?? "").matchAll(IMPORT)) {
      const file = resolver.resolve(path, source);
      if (file) seen.add(file);
    }
  }
  return [...seen].sort();
}

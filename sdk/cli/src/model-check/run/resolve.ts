/** Which file, or which package, an `import` means. */

import { posix } from "node:path";

/** The files of a repository, by their path from its top, with `/`. */
export interface SourceFiles {
  has(path: string): boolean;
  read(path: string): string | undefined;
  /** Every path, sorted. */
  paths(): readonly string[];
}

const ENDINGS = [".ts", ".tsx", ".js", ".jsx", ".mjs", ".json"];

/** Whether a file lies in a folder, however deep; `.` is the top of the repository. */
export const isInside = (path: string, dir: string): boolean =>
  dir === "." || path.startsWith(`${dir}/`);

/** What a JSON file holds; `undefined` when it is not there or is no JSON. */
export function jsonAt(files: SourceFiles, path: string): unknown {
  try {
    return JSON.parse(files.read(path) ?? "") as unknown;
  } catch {
    return undefined;
  }
}

/** A path without its ending; the index of a folder is the folder. */
const bare = (path: string): string =>
  path.replace(/(?:\/index)?(?:\.(?:[mc]?[jt]sx?|json))?$/, "");

export class Resolver {
  private readonly files: SourceFiles;
  /** The folders of the repository's own packages, by name. */
  private readonly packages = new Map<string, string>();
  private readonly known = new Map<string, string | undefined>();

  constructor(files: SourceFiles) {
    this.files = files;
    for (const path of files.paths()) {
      if (posix.basename(path) !== "package.json" || path.includes("node_modules/")) continue;
      const manifest = jsonAt(files, path) as { name?: string } | undefined;
      if (manifest?.name) this.packages.set(manifest.name, posix.dirname(path));
    }
  }

  /** The file that `source` means in the file `from`; `undefined` for an installed package. */
  resolve(from: string, source: string): string | undefined {
    const key = `${posix.dirname(from)}\n${source}`;
    if (!this.known.has(key)) {
      const places = this.placesOf(from, source.replace(/\?.*$/, ""));
      this.known.set(key, places.map((path) => this.fileAt(path)).find(Boolean));
    }
    return this.known.get(key);
  }

  /** Where the file may lie, without its ending. */
  private placesOf(from: string, source: string): string[] {
    if (source.startsWith(".")) return [posix.join(posix.dirname(from), source)];
    const [, name = "", rest = ""] = /^(@[^/]+\/[^/]+|[^/]+)\/?(.*)$/.exec(source) ?? [];
    // `@/data/rows` is `src/data/rows` of the app the import stands in.
    const alias = /^[@~#]?\/(.*)$/.exec(source)?.[1];
    const dir = alias === undefined ? this.packages.get(name) : this.packagesAround(from)[0];
    if (dir === undefined) return this.likeNamed(from, source, name);
    return [posix.join(dir, "src", alias ?? rest), posix.join(dir, alias ?? rest)];
  }

  /** An alias is mostly called like its folder: `@data/sales` is the one file that ends in `/data/sales`. */
  private likeNamed(from: string, source: string, name: string): string[] {
    const named = /^[@~#$]([^/].*)$/.exec(source)?.[1];
    const around = this.packagesAround(from);
    const [dir] = around;
    if (!named || !dir) return [];
    // A name that a manifest has is that of an installed package.
    const manifests = around.map((each) => this.files.read(posix.join(each, "package.json")));
    if (manifests.some((text) => text?.includes(`"${name}"`))) return [];
    const isLike = (path: string): boolean => `/${bare(path)}`.endsWith(`/${bare(named)}`);
    const found = this.files.paths().filter((path) => isInside(path, dir) && isLike(path));
    return found.length === 1 ? found : [];
  }

  /** The packages that a file lies in, the nearest first. */
  private packagesAround(from: string): string[] {
    const dir = posix.dirname(from);
    const own = this.files.has(posix.join(dir, "package.json")) ? [dir] : [];
    return dir === "." || dir === "/" ? own : [...own, ...this.packagesAround(dir)];
  }

  /** The file a path stands for: itself, with an ending, or the index of a folder. */
  private fileAt(path: string): string | undefined {
    const bare = path.replace(/\.[mc]?jsx?$/, "");
    const names = [path, ...ENDINGS.map((end) => bare + end)];
    return [...names, ...ENDINGS.map((end) => `${path}/index${end}`)].find(this.files.has);
  }
}

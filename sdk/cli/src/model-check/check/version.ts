/** One version of a repository, read: what its apps ask, and its data models. */

import { type AppFiles, appsIn } from "../asks/apps.js";
import { type AppReading, readApp } from "../asks/read-app.js";
import { type DataModel, type KnownFiles, modelsIn } from "../model/data-model.js";
import { Definitions } from "../model/definitions.js";
import type { Engine } from "../model/engine.js";
import { setAside } from "../model/set-aside.js";
import { Modules, ParsedFiles } from "../run/modules.js";
import { isInside, Resolver, type SourceFiles } from "../run/resolve.js";

export interface Version {
  files: SourceFiles;
  apps: AppReading[];
  models: DataModel[];
  /** What the fields of one of its models are made of. */
  definitions(model: DataModel): Definitions;
}

/** Reads versions one after the other, and keeps what they have in common. */
export class VersionReader {
  private readonly parsed = new ParsedFiles();
  private readonly known: KnownFiles = new Map();

  constructor(private readonly engine: Engine) {}

  /** An app that is the same in `like`, a version read before, is not read again. */
  read(files: SourceFiles, like?: Version): Version {
    const resolver = new Resolver(files);
    const modules = new Modules(files, resolver, this.parsed);
    const apps = appsIn(files, resolver).map((app) => {
      const known = like?.apps.find((reading) => isSame(app, files, reading, like.files));
      return known ?? readApp(app, files, modules);
    });
    const models = modelsIn(files, this.known);
    for (const model of models) setAside(model, files, this.engine);
    return { files, apps, models, definitions: definedBy(files, apps) };
  }
}

/** Not a part of `read`: what it gives would hold on to `like`, and that one to the version before it. */
function definedBy(files: SourceFiles, apps: readonly AppReading[]): Version["definitions"] {
  const known = new Map<DataModel, Definitions>();
  return (model) => {
    const own = known.get(model) ?? new Definitions(model, files, sqlFilesOf(files, model, apps));
    known.set(model, own);
    return own;
  };
}

/** The same data model in another version: that of its folder, or the only one when the folder has moved. */
export function sameModel({ dir }: DataModel, own: Version, other: Version): DataModel | undefined {
  const isOnly = own.models.length === 1 && other.models.length === 1;
  return other.models.find((each) => isOnly || each.dir === dir);
}

/** A version without any data model has that of the other one with nothing in it: it answers no question. */
export const orEmpty = (version: Version, { models }: Version): Version =>
  version.models.length > 0 ? version : { ...version, models: models.map(emptied) };

const emptied = (model: DataModel): DataModel => ({
  ...model,
  views: new Map(),
  topics: new Map(),
  broken: []
});

/** SQL files of the workspace; an app's own are its own business. */
function sqlFilesOf(files: SourceFiles, { dir }: DataModel, apps: readonly AppReading[]): string[] {
  return files
    .paths()
    .filter(
      (path) =>
        path.endsWith(".sql") &&
        isInside(path, dir) &&
        !apps.some(({ app }) => isInside(path, app.dir))
    );
}

const isSame = (
  app: AppFiles,
  files: SourceFiles,
  { app: other }: AppReading,
  others: SourceFiles
): boolean =>
  app.dir === other.dir &&
  app.name === other.name &&
  app.paths.join() === other.paths.join() &&
  app.aside.join() === other.aside.join() &&
  [...app.paths, ...app.aside].every((path) => files.read(path) === others.read(path));

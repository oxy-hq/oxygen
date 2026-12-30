/** The files of an app as they see each other: what each one exports, and imports. */

import { type Node, type NodeOf, parse } from "../source.js";
import { packageExports } from "./built-ins.js";
import { Machine } from "./machine.js";
import { DEFAULT, declaredBy, LazyScope } from "./names.js";
import { jsonAt, type Resolver, type SourceFiles } from "./resolve.js";
import { Scope } from "./scope.js";
import { isUnknown, Unknown } from "./unknown.js";

type Program = NodeOf<"Program">;

/** An exported name: a name of this file, or of the file at `source`. */
interface Exported {
  local: string;
  source?: string;
}

/** More files than any one repository has: what is left over from other versions goes. */
const MOST_KEPT = 4000;

/** Files read before, by what they hold, so that two versions of an app share most of the work. */
export class ParsedFiles {
  private readonly known = new Map<string, Program>();

  read(path: string, text: string): Program {
    const key = `${path.replace(/^.*\./, "")} ${text}`;
    const found = this.known.get(key) ?? parse(path, text);
    if (this.known.size > MOST_KEPT) this.known.clear();
    this.known.set(key, found);
    return found;
  }
}

/** One file. */
export class Module {
  readonly path: string;
  readonly program: Program;
  readonly exported = new Map<string, Exported>();
  /** Files of which everything is exported again. */
  readonly passedOn: string[] = [];
  private readonly modules: Modules;

  constructor(path: string, program: Program, modules: Modules) {
    this.path = path;
    this.program = program;
    this.modules = modules;
    for (const statement of program.body) this.addExports(statement);
  }

  /** What its names stand for. They are worked out anew on every way through the source. */
  get scope(): Scope {
    const { modules, path, program } = this;
    const { machine } = modules;
    return machine.once(this, () => {
      const importer = (source: unknown, name: string): unknown =>
        modules.imported(path, source, name);
      return new LazyScope(program.body, new Scope(machine), { importer });
    });
  }

  private addExports(statement: Node): void {
    if (statement.type === "ExportAllDeclaration") this.passedOn.push(statement.source.value);
    if (statement.type === "ExportDefaultDeclaration") {
      this.exported.set("default", { local: declaredBy(statement)[0]?.[0] ?? DEFAULT });
    }
    if (statement.type !== "ExportNamedDeclaration") return;
    for (const [local] of declaredBy(statement)) this.exported.set(local, { local });
    const source = statement.source?.value;
    for (const each of statement.specifiers) {
      const { exported } = each;
      const name = exported.type === "Identifier" ? exported.name : exported.value;
      this.exported.set(name, { local: "local" in each ? each.local.name : "*", source });
    }
  }
}

export class Modules {
  readonly machine = new Machine();
  /** Files that were not understood. */
  readonly unread = new Set<string>();
  private readonly files: SourceFiles;
  private readonly resolver: Resolver;
  private readonly parsed: ParsedFiles;
  private readonly loaded = new Map<string, Module | undefined>();

  constructor(files: SourceFiles, resolver: Resolver, parsed = new ParsedFiles()) {
    this.files = files;
    this.resolver = resolver;
    this.parsed = parsed;
  }

  /** The file at `path`; `undefined` when it is not there or not understood. */
  load(path: string): Module | undefined {
    if (!this.loaded.has(path)) this.loaded.set(path, this.read(path));
    return this.loaded.get(path);
  }

  private read(path: string): Module | undefined {
    const text = this.files.read(path);
    if (text === undefined || !/\.[mc]?[jt]sx?$/.test(path)) return undefined;
    try {
      return new Module(path, this.parsed.read(path, text), this);
    } catch {
      this.unread.add(path);
      return undefined;
    }
  }

  /** What `path` gets when it imports `name` from `source`. */
  imported(path: string, source: unknown, name: string): unknown {
    if (typeof source !== "string") return new Unknown();
    const file = this.resolver.resolve(path, source);
    if (!file) {
      const known = this.machine.once(source, () => packageExports(source, this.machine));
      return known[name === "*" ? "default" : name] ?? new Unknown();
    }
    if (file.endsWith(".json")) {
      const value = jsonAt(this.files, file);
      return name === "default" || name === "*" ? value : new Unknown();
    }
    return name === "*" ? this.everything(file) : this.value(file, name);
  }

  /** The value the file at `path` exports as `name`. */
  value(path: string, name: string, asked = new Set<string>()): unknown {
    const module = asked.has(path) ? undefined : this.load(path);
    if (!module) return new Unknown();
    asked.add(path);
    const found = module.exported.get(name);
    if (found?.source !== undefined) return this.imported(path, found.source, found.local);
    if (found) return module.scope.find(found.local)?.value ?? new Unknown();
    for (const source of module.passedOn) {
      const file = this.resolver.resolve(path, source);
      const value = file ? this.value(file, name, asked) : undefined;
      if (value !== undefined && !isUnknown(value)) return value;
    }
    return new Unknown();
  }

  /** `import * as all`: each part is worked out when it is read. */
  private everything(path: string): unknown {
    const all = {};
    for (const name of this.namesOf(path)) {
      Object.defineProperty(all, name, { enumerable: true, get: () => this.value(path, name) });
    }
    return all;
  }

  /** What a file exports, with what it passes on from other files. */
  private namesOf(path: string, asked = new Set<string>()): string[] {
    const module = asked.has(path) ? undefined : this.load(path);
    if (!module) return [];
    asked.add(path);
    const others = module.passedOn.flatMap((source) => {
      const file = this.resolver.resolve(path, source);
      return file ? this.namesOf(file, asked).filter((name) => name !== "default") : [];
    });
    return [...new Set([...module.exported.keys(), ...others])];
  }
}

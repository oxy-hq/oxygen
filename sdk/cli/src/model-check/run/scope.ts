/** The names one place in the source can see. */

import type { Machine } from "./machine.js";
import { Unknown } from "./unknown.js";

/** A value that is worked out only when somebody asks for it. */
export class Later {
  readonly make: () => unknown;

  constructor(make: () => unknown) {
    this.make = make;
  }
}

export const now = (value: unknown): unknown => (value instanceof Later ? value.make() : value);

/** What a file gets when it imports `name` from `source`. */
export type Importer = (source: unknown, name: string) => unknown;

export class Scope {
  readonly machine: Machine;
  readonly parent?: Scope;
  /** What `this` is inside; `undefined` leaves it to the scope around. */
  self?: { value: unknown };
  protected readonly bindings = new Map<string, { value: unknown }>();

  constructor(machine: Machine, parent?: Scope) {
    this.machine = machine;
    this.parent = parent;
  }

  inside(): Scope {
    return new Scope(this.machine, this);
  }

  /** The name in this scope itself. */
  own(name: string): { value: unknown } | undefined {
    const found = this.bindings.get(name);
    if (found) found.value = now(found.value);
    return this.bindings.get(name);
  }

  find(name: string): { value: unknown } | undefined {
    return this.own(name) ?? this.parent?.find(name);
  }

  declare(name: string, value: unknown): void {
    this.bindings.set(name, { value });
  }

  /** Declares names that `make` declares again, with their values, when one of them is asked for. */
  declareLater(names: readonly string[], make: () => void): void {
    for (const name of names) this.declare(name, new Later(make));
  }

  /** Gives a name that exists already another value. */
  assign(name: string, value: unknown): void {
    const binding = this.find(name);
    if (binding) binding.value = value;
  }

  whatThisIs(): unknown {
    return this.self ? this.self.value : this.parent?.whatThisIs();
  }

  imported(source: unknown, name: string): unknown {
    return this.parent ? this.parent.imported(source, name) : new Unknown();
  }
}

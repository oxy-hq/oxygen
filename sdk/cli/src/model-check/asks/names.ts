/**
 * The names that a function goes by in an app. A hook may be given another one
 * on its way to a screen: by an import, a variable, or an object that holds it.
 * They are read from the words alone. Every call by one of them is looked at,
 * and what it really calls is worked out there.
 */

/** Functions that hand back the function they are given. */
export const WRAPPERS = "useCallback|useEffectEvent|useMemo|memo|forwardRef";

/** What a file exports as its default, which every importer names as it likes. */
export const DEFAULT = "default";

const NAME = "([\\w$]+)";
const WRAPPED = `(?:(?:\\w+\\.)?(?:${WRAPPERS})\\(\\s*)?`;

/** The names between the brackets of an import or an export. */
const PASSED = /\b(?:import|export)\s*(?:[\w$]+\s*,\s*)?\{([^{}]*)\}/g;
/** `useRows as useAll` */
const AS = new RegExp(`${NAME}\\s+as\\s+${NAME}`, "g");
/** `const useAll: Hook = useRows;` and `const Table = memo(Rows);` */
const IS = new RegExp(
  `\\b(?:const|let|var)\\s+${NAME}\\s*(?::[^=;\\n]*)?=\\s*${WRAPPED}${NAME}\\s*(?=[;,)\\n]|$)`,
  "g"
);
/** `{ all: useRows }`: of all that objects hold, only hooks. */
const HOLDS = new RegExp(`${NAME}\\s*:\\s*(use[A-Z][\\w$]*)\\s*(?=[,}\\n])`, "g");
const EXPORTS = new RegExp(
  `\\bexport\\s+default\\s+(?:(?:async\\s+)?function\\s*\\*?\\s*|${WRAPPED})${NAME}`,
  "g"
);
/** `import Table from "./Rows"` and `const Table = lazy(() => import("./Rows"))` */
const IMPORTS = new RegExp(
  `\\bimport\\s+${NAME}\\s*(?=,|from\\b)|${NAME}\\s*=\\s*(?:\\w+\\.)?lazy\\(`,
  "g"
);

export class Names {
  /** By a name, those that the same thing is given elsewhere. */
  private readonly others = new Map<string, Set<string>>();

  constructor(texts: Iterable<string>) {
    for (const text of texts) {
      for (const [, passed = ""] of text.matchAll(PASSED)) {
        for (const [, name, other] of passed.matchAll(AS)) this.add(name, other);
      }
      for (const [, other, name] of text.matchAll(IS)) this.add(name, other);
      for (const [, other, name] of text.matchAll(HOLDS)) this.add(name, other);
      for (const [, name] of text.matchAll(EXPORTS)) this.add(name, DEFAULT);
      for (const [, name, lazy] of text.matchAll(IMPORTS)) this.add(DEFAULT, name ?? lazy);
    }
  }

  private add(name = "", other = ""): void {
    this.others.set(name, (this.others.get(name) ?? new Set()).add(other));
  }

  /** `names`, and every other one that these lead to. */
  with(names: Iterable<string>): Set<string> {
    const all = new Set(names);
    // A set takes new items while it is gone through.
    for (const name of all) for (const other of this.others.get(name) ?? []) all.add(other);
    return all;
  }
}

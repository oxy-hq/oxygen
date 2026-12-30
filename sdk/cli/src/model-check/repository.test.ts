import { describe, expect, it } from "vitest";
import { OwnRepository, textsOf } from "./own-repository.js";
import { filesAt } from "./repository.js";

describe("the files of a commit", () => {
  it("are read whole, whatever is in them, and once for what is the same", () => {
    const repository = new OwnRepository();
    const texts = { "a.yml": "é\n\0é", "b.yml": "", "sub/with space.sql": "one\ntwo\n" };
    const first = repository.commit(texts);
    const second = repository.commit({ "0.yml": "new" });
    const known = new Map<string, string>();
    expect(textsOf(filesAt(repository.top, first, known))).toEqual(texts);
    // What is known already is not asked for again.
    for (const blob of known.keys()) known.set(blob, "known");
    const { "0.yml": added, ...others } = textsOf(filesAt(repository.top, second, known));
    expect(added).toBe("new");
    expect(new Set(Object.values(others))).toEqual(new Set(["known"]));
  });
});

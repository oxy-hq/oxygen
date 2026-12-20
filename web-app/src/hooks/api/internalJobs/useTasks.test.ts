// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { dedupeByTaskId } from "./useTasks";

describe("dedupeByTaskId", () => {
  it("keeps the first occurrence of each task and the order", () => {
    const rows = [
      { task_id: "a", n: 1 },
      { task_id: "b", n: 2 },
      { task_id: "a", n: 3 },
      { task_id: "c", n: 4 },
      { task_id: "b", n: 5 }
    ];
    expect(dedupeByTaskId(rows)).toEqual([
      { task_id: "a", n: 1 },
      { task_id: "b", n: 2 },
      { task_id: "c", n: 4 }
    ]);
  });

  it("leaves a list without repeats alone", () => {
    expect(dedupeByTaskId([])).toEqual([]);
    expect(dedupeByTaskId([{ task_id: "x" }])).toEqual([{ task_id: "x" }]);
  });
});

import { describe, expect, it } from "vitest";
import { cn as utilsCn } from "../utils/cn";
import { cn } from "./utils";

/**
 * The design system's type scale adds font sizes tailwind-merge does not know
 * (`text-3xs`, `text-2xs`, `text-md`, `text-ref-*`). Unregistered, it reads one as a
 * text colour and drops it when a colour comes after it, or keeps two sizes.
 */
describe("cn and the type scale", () => {
  it.each(["text-3xs", "text-2xs", "text-md", "text-ref-sm"])(
    "keeps %s beside a colour",
    (size) => {
      expect(cn(size, "text-muted-foreground").split(" ")).toEqual([size, "text-muted-foreground"]);
    }
  );

  it("lets a later size win over an earlier one", () => {
    expect(cn("text-xs", "text-md")).toBe("text-md");
    expect(cn("text-md", "text-2xs")).toBe("text-2xs");
  });

  it("is the same function from either import path", () => {
    expect(utilsCn).toBe(cn);
  });
});

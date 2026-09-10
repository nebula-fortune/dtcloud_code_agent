import { describe, expect, it } from "vitest";
import { groupSearchResults, matchSegments } from "./searchGrouping";
import type { SearchResult } from "../types/search";

function hit(file: string, line: number): SearchResult {
  return { file, line, column: 1, text: "x", before: "", after: "" };
}

describe("groupSearchResults", () => {
  it("groups by file preserving encounter order and flat indexes", () => {
    const groups = groupSearchResults([
      hit("a.ts", 1),
      hit("b.ts", 5),
      hit("a.ts", 9),
    ]);
    expect(groups.map((g) => g.file)).toEqual(["a.ts", "b.ts"]);
    expect(groups[0]!.items.map((i) => i.index)).toEqual([0, 2]);
    expect(groups[0]!.items.map((i) => i.result.line)).toEqual([1, 9]);
    expect(groups[1]!.items[0]!.index).toBe(1);
  });

  it("returns an empty array for empty input", () => {
    expect(groupSearchResults([])).toEqual([]);
  });
});

describe("matchSegments", () => {
  it("splits literal matches without treating metacharacters as regex", () => {
    const segments = matchSegments("a.b axb", "a.b");
    expect(segments).toEqual([
      { text: "a.b", match: true },
      { text: " axb", match: false },
    ]);
  });

  it("highlights the regex itself in regex mode (fixes regex/literal mismatch)", () => {
    // 后端按正则 \d+ 命中 "42"；旧实现按字面量 "\d+" 找不到任何高亮
    const segments = matchSegments("v42 final", "\\d+", { regexMode: true });
    expect(segments).toEqual([
      { text: "v", match: false },
      { text: "42", match: true },
      { text: " final", match: false },
    ]);
  });

  it("respects case sensitivity", () => {
    expect(matchSegments("Foo foo", "foo", { caseSensitive: true })).toEqual([
      { text: "Foo ", match: false },
      { text: "foo", match: true },
    ]);
    expect(matchSegments("Foo foo", "foo")).toEqual([
      { text: "Foo", match: true },
      { text: " ", match: false },
      { text: "foo", match: true },
    ]);
  });

  it("returns the whole text as one segment for empty or invalid input", () => {
    expect(matchSegments("abc", "")).toEqual([{ text: "abc", match: false }]);
    expect(matchSegments("abc", "(", { regexMode: true })).toEqual([{ text: "abc", match: false }]);
  });
});

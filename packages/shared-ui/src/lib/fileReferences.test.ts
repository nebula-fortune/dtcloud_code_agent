import { afterEach, describe, expect, it } from "vitest";
import {
  activeFileReference,
  fileReferencesIn,
  insertFileReference,
  loadRecentFileReferences,
  rankFilePaths,
  rememberFileReference,
  removeFileReference,
} from "./fileReferences";

describe("activeFileReference", () => {
  it("detects @ and # markers at start or after whitespace", () => {
    expect(activeFileReference("@src/ma", 7)).toMatchObject({ marker: "@", query: "src/ma" });
    expect(activeFileReference("看下 #to", 7)).toMatchObject({ marker: "#", query: "to" });
  });

  it("ignores markers glued to a word (email-like) and empty queries", () => {
    expect(activeFileReference("mail a@b.com", 12)).toBeNull();
    expect(activeFileReference("done", 4)).toBeNull();
  });

  it("reports the anchor so replacement starts at the marker", () => {
    const ref = activeFileReference("hi @src/main.rs", 15);
    expect(ref).not.toBeNull();
    expect(ref!.anchor).toBe(3);
    expect(ref!.cursor).toBe(15);
  });
});

describe("insertFileReference", () => {
  it("replaces the active fragment and places the cursor after the token", () => {
    const active = activeFileReference("看 @src/ma", 9)!;
    const { text, cursor } = insertFileReference("看 @src/ma", active, "src/main.rs");
    expect(text).toBe("看 @src/main.rs ");
    expect(cursor).toBe(text.length);
  });

  it("braces paths containing spaces and normalizes backslashes", () => {
    const active = activeFileReference("go @", 4)!;
    const { text } = insertFileReference("go @", active, ".\\docs\\my file.md");
    expect(text).toBe("go @{docs/my file.md} ");
  });
});

describe("fileReferencesIn", () => {
  it("collects @/# tokens, braced paths and dedupes", () => {
    expect(
      fileReferencesIn("看 @a.ts 和 #{my dir/b.rs} 再提 @a.ts 与 #c.rs"),
    ).toEqual(["a.ts", "my dir/b.rs", "c.rs"]);
  });

  it("ignores markers embedded in words", () => {
    expect(fileReferencesIn("mail a@b.com")).toEqual([]);
  });
});

describe("removeFileReference", () => {
  it("removes only the matching path and collapses leftover spacing", () => {
    expect(removeFileReference("看 @a.ts  和 #b.rs", "a.ts")).toBe("看 和 #b.rs");
    expect(removeFileReference("go #{my dir/b.rs} now", "my dir/b.rs")).toBe("go now");
  });
});

describe("rankFilePaths", () => {
  const paths = [
    "src/components/chat/InputArea.tsx",
    "src/chat.tsx",
    "docs/chat.md",
    "src/main.rs",
  ];

  it("ranks basename hits before directory hits, drops non-matches", () => {
    expect(rankFilePaths(paths, "chat")).toEqual([
      "src/chat.tsx",
      "docs/chat.md",
      "src/components/chat/InputArea.tsx",
    ]);
    expect(rankFilePaths(paths, "zzz")).toEqual([]);
  });

  it("falls back to fuzzy subsequence matching, tie-broken by path length", () => {
    // "sc" 直接命中 src/chat.tsx 与 src/main.rs 的开头（basename 不含
    // "sc"，同为 +100），并列时短路径 src/main.rs（11 字符）决胜；
    // docs/chat.md 与 InputArea 路径经子序列匹配（+200 起步，含间隙罚分）。
    expect(rankFilePaths(paths, "sc")).toEqual([
      "src/main.rs",
      "src/chat.tsx",
      "src/components/chat/InputArea.tsx",
      "docs/chat.md",
    ]);
  });

  it("empty query returns the first paths up to the limit", () => {
    expect(rankFilePaths(paths, "", 2)).toEqual(paths.slice(0, 2));
  });
});

describe("recent file references storage", () => {
  afterEach(() => localStorage.clear());

  it("moves a repeated path to the front and caps history at 8", () => {
    rememberFileReference("a.rs");
    rememberFileReference("b.rs");
    expect(rememberFileReference("a.rs")).toEqual(["a.rs", "b.rs"]);
    for (let i = 0; i < 10; i += 1) rememberFileReference(`f${i}.rs`);
    expect(loadRecentFileReferences()).toHaveLength(8);
    expect(loadRecentFileReferences()[0]).toBe("f9.rs");
  });

  it("tolerates corrupt storage and failing writes", () => {
    localStorage.setItem("dtcloud.recent-context-files", "{not json");
    expect(loadRecentFileReferences()).toEqual([]);
    const throwing: Storage = {
      ...localStorage,
      setItem: () => {
        throw new Error("quota");
      },
    };
    expect(rememberFileReference("a.rs", throwing)).toEqual(["a.rs"]);
  });
});

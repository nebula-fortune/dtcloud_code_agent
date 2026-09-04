import { describe, expect, it } from "vitest";
import { GIT_STATUS_KIND_LABEL_KEYS, gitStatusMeta } from "./gitStatus";

describe("gitStatusMeta", () => {
  it("maps known porcelain letters to semantic kinds and colors", () => {
    expect(gitStatusMeta("M")).toEqual({ label: "M", kind: "modified", color: "var(--color-warning)" });
    expect(gitStatusMeta("A")).toEqual({ label: "A", kind: "added", color: "var(--color-success)" });
    expect(gitStatusMeta("D")).toEqual({ label: "D", kind: "deleted", color: "var(--color-danger)" });
    expect(gitStatusMeta("R")).toEqual({ label: "R", kind: "renamed", color: "var(--color-warning)" });
    expect(gitStatusMeta("?")).toEqual({ label: "?", kind: "untracked", color: "var(--content-3)" });
  });

  it("passes unknown letters through as other", () => {
    expect(gitStatusMeta("C")).toEqual({ label: "C", kind: "other", color: "var(--content-3)" });
  });

  it("provides a label key for every kind", () => {
    for (const meta of ["M", "A", "D", "R", "?", "C"].map(gitStatusMeta)) {
      expect(GIT_STATUS_KIND_LABEL_KEYS[meta.kind]).toMatch(/^git\.status/);
    }
  });
});

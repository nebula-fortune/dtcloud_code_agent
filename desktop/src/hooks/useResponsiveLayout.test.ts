import { describe, expect, it } from "vitest";
import { COMPACT_LAYOUT_MAX_WIDTH, isCompactLayout } from "./useResponsiveLayout";

describe("isCompactLayout", () => {
  it("keeps the editor usable at and below the compact breakpoint", () => {
    expect(isCompactLayout(COMPACT_LAYOUT_MAX_WIDTH - 1)).toBe(true);
    expect(isCompactLayout(COMPACT_LAYOUT_MAX_WIDTH)).toBe(true);
    expect(isCompactLayout(COMPACT_LAYOUT_MAX_WIDTH + 1)).toBe(false);
  });
});

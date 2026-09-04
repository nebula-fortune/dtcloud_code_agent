import { renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { useBottomPanelKeepAlive } from "./useBottomPanelKeepAlive";
import type { BottomPanelTab } from "../types";

describe("useBottomPanelKeepAlive", () => {
  it("starts empty", () => {
    const { result } = renderHook(({ tab }) => useBottomPanelKeepAlive(tab), {
      initialProps: { tab: null as BottomPanelTab | null },
    });
    expect(result.current.size).toBe(0);
  });

  it("marks keep-alive tabs once activated and never removes them", () => {
    const { result, rerender } = renderHook(({ tab }) => useBottomPanelKeepAlive(tab), {
      initialProps: { tab: null as BottomPanelTab | null },
    });
    rerender({ tab: "terminal" });
    expect(result.current.has("terminal")).toBe(true);
    // 切走其他 tab / 关闭面板都不移除——卸载即丢终端会话
    rerender({ tab: "diff" });
    expect(result.current.has("terminal")).toBe(true);
    rerender({ tab: null });
    expect(result.current.has("terminal")).toBe(true);
    rerender({ tab: "review" });
    expect(result.current.has("review")).toBe(true);
    expect(result.current.size).toBe(2);
  });

  it("ignores non-keep-alive tabs", () => {
    const { result, rerender } = renderHook(({ tab }) => useBottomPanelKeepAlive(tab), {
      initialProps: { tab: null as BottomPanelTab | null },
    });
    rerender({ tab: "diff" });
    rerender({ tab: "figma" });
    expect(result.current.size).toBe(0);
  });
});

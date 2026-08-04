import { describe, expect, it } from "vitest";
import { defaultSidebarState, parseSidebarState } from "../sidebarState";

describe("sidebar state", () => {
  it("accepts supported persisted values", () => {
    expect(parseSidebarState('{"mode":"hidden","panel":"sessions"}')).toEqual({
      mode: "hidden",
      panel: "sessions",
    });
  });

  it("rejects invalid JSON and unsupported values", () => {
    expect(parseSidebarState("not-json")).toBeNull();
    expect(parseSidebarState('{"mode":"wide","panel":"explorer"}')).toBeNull();
    expect(parseSidebarState('{"mode":"full","panel":"unknown"}')).toBeNull();
  });

  it("uses compact on narrow screens and full on wide screens", () => {
    expect(defaultSidebarState(true).mode).toBe("compact");
    expect(defaultSidebarState(false).mode).toBe("full");
  });
});

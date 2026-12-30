import { describe, expect, it } from "vitest";
import { navRegistry } from "../navItems";

describe("navItems registry", () => {
  it("derives the desktop primary column in the historical order", () => {
    expect(navRegistry.desktopPrimary().map((i) => i.id)).toEqual([
      "explorer",
      "search",
      "sessions",
      "git",
      "settings",
    ]);
  });

  it("derives mobile primary (bottom bar) and overflow (more sheet) groupings", () => {
    expect(navRegistry.mobilePrimary().map((i) => i.id)).toEqual(["explorer", "sessions"]);
    expect(navRegistry.mobileOverflow().map((i) => i.id)).toEqual([
      "search",
      "git",
      "skills",
      "rules",
      "memories",
      "automations",
      "subagents",
      "mcp",
      "settings",
      "tools",
    ]);
  });

  it("gives every item an icon and label key", () => {
    for (const item of navRegistry.items) {
      expect(item.icon).toBeTruthy();
      expect(item.labelKey).toBe(`panel.${item.id}`);
    }
  });
});

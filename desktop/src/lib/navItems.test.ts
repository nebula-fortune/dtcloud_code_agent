import { describe, expect, it } from "vitest";
import { NAV_GROUP_ORDER, navGroups, navRegistry, SIDEBAR_NAV_ITEMS } from "./navItems";
import type { SidebarPanel } from "../types";

const ALL_SIDEBAR_PANELS: SidebarPanel[] = [
  "explorer", "search", "git", "skills", "rules", "memories",
  "dtcloud", "dtframe", "mcp", "spec", "remote", "resources", "settings",
];

describe("desktop nav registry", () => {
  it("registers every sidebar panel exactly once", () => {
    expect(navRegistry.items).toHaveLength(ALL_SIDEBAR_PANELS.length);
    for (const panel of ALL_SIDEBAR_PANELS) {
      expect(navRegistry.byId(panel)?.id).toBe(panel);
    }
  });

  it("keeps the ActivityBar order in desktopPrimary()", () => {
    expect(navRegistry.desktopPrimary().map((i) => i.id)).toEqual(
      SIDEBAR_NAV_ITEMS.map((i) => i.id),
    );
    expect(navRegistry.desktopOverflow()).toEqual([]);
  });

  it("groups items in the declared group order without losing any", () => {
    const groups = navGroups();
    expect(groups.map((g) => g.id)).toEqual([...NAV_GROUP_ORDER]);
    expect(groups.flatMap((g) => g.items.map((i) => i.id))).toEqual(
      SIDEBAR_NAV_ITEMS.map((i) => i.id),
    );
  });

  it("carries i18n label keys for every item", () => {
    for (const item of SIDEBAR_NAV_ITEMS) {
      expect(item.labelKey).toBe(`sidebar.${item.id}`);
    }
  });
});

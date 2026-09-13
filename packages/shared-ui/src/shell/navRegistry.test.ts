import { describe, expect, it } from "vitest";
import { createNavRegistry, type NavItem } from "./navRegistry";

const items: NavItem[] = [
  { id: "explorer", icon: "files", labelKey: "panel.explorer", placement: "primary", mobilePrimary: true },
  { id: "search", icon: "search", labelKey: "panel.search", placement: "primary", mobilePrimary: true },
  { id: "git", icon: "git", labelKey: "panel.git", placement: "primary" },
  { id: "settings", icon: "settings", labelKey: "panel.settings", placement: "overflow" },
  { id: "mcp", icon: "mcp", labelKey: "panel.mcp", placement: "overflow" },
];

describe("createNavRegistry", () => {
  it("exposes items and byId lookup", () => {
    const registry = createNavRegistry(items);
    expect(registry.items).toHaveLength(5);
    expect(registry.byId("git")?.icon).toBe("git");
    expect(registry.byId("nope")).toBeUndefined();
  });

  it("derives desktop primary/overflow lists by placement", () => {
    const registry = createNavRegistry(items);
    expect(registry.desktopPrimary().map((i) => i.id)).toEqual(["explorer", "search", "git"]);
    expect(registry.desktopOverflow().map((i) => i.id)).toEqual(["settings", "mcp"]);
  });

  it("derives mobile primary/overflow lists from mobilePrimary flag", () => {
    const registry = createNavRegistry(items);
    expect(registry.mobilePrimary().map((i) => i.id)).toEqual(["explorer", "search"]);
    expect(registry.mobileOverflow().map((i) => i.id)).toEqual(["git", "settings", "mcp"]);
  });

  it("sorts by order, falling back to registration order", () => {
    const registry = createNavRegistry([
      { id: "a", icon: "files", labelKey: "k.a", placement: "primary", order: 20 },
      { id: "b", icon: "files", labelKey: "k.b", placement: "primary" },
      { id: "c", icon: "files", labelKey: "k.c", placement: "primary", order: 1 },
    ]);
    expect(registry.desktopPrimary().map((i) => i.id)).toEqual(["b", "c", "a"]);
  });

  it("returns fresh arrays so callers cannot mutate the registry", () => {
    const registry = createNavRegistry(items);
    const first = registry.desktopPrimary();
    first.pop();
    expect(registry.desktopPrimary()).toHaveLength(3);
  });

  it("throws on duplicate ids (config error, must surface in development)", () => {
    expect(() =>
      createNavRegistry([
        { id: "git", icon: "git", labelKey: "k.1", placement: "primary" },
        { id: "git", icon: "git", labelKey: "k.2", placement: "overflow" },
      ]),
    ).toThrow(/duplicate nav item id "git"/);
  });
});

import { describe, expect, it } from "vitest";
import { APP_SHORTCUTS, displayShortcut } from "../shortcuts";

describe("shortcuts registry", () => {
  it("declares the global app shortcuts", () => {
    expect(APP_SHORTCUTS.map((d) => [d.id, d.keys])).toEqual([
      ["toggleSidebar", "mod+b"],
      ["newSession", "mod+n"],
      ["togglePalette", "mod+p"],
      ["openPalette", "mod+k"],
      ["toggleTheme", "mod+t"],
      ["escape", "escape"],
    ]);
  });

  it("formats keys for display the same way the palette/dialog show them", () => {
    expect(displayShortcut("newSession")).toBe("Ctrl+N");
    expect(displayShortcut("toggleSidebar")).toBe("Ctrl+B");
    expect(displayShortcut("togglePalette")).toBe("Ctrl+P");
    expect(displayShortcut("openPalette")).toBe("Ctrl+K");
    expect(displayShortcut("toggleTheme")).toBe("Ctrl+T");
    expect(displayShortcut("escape")).toBe("Esc");
  });

  it("has unique ids", () => {
    expect(new Set(APP_SHORTCUTS.map((d) => d.id)).size).toBe(APP_SHORTCUTS.length);
  });
});

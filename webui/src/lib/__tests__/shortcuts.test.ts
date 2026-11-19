import { describe, expect, it } from "vitest";
import { APP_SHORTCUTS, displayShortcut } from "../shortcuts";

describe("shortcuts registry", () => {
  it("declares the global app shortcuts", () => {
    // mod+alt 组合是有意为之：裸 mod+n / mod+t 是浏览器保留键，页面拦不到。
    expect(APP_SHORTCUTS.map((d) => [d.id, d.keys])).toEqual([
      ["toggleSidebar", "mod+b"],
      ["newSession", "mod+alt+n"],
      ["togglePalette", "mod+p"],
      ["openPalette", "mod+k"],
      ["toggleTheme", "mod+alt+t"],
      ["focusSessionSearch", "mod+shift+f"],
      ["escape", "escape"],
    ]);
  });

  it("formats keys for display the same way the palette/dialog show them", () => {
    expect(displayShortcut("newSession")).toBe("Ctrl+Alt+N");
    expect(displayShortcut("toggleSidebar")).toBe("Ctrl+B");
    expect(displayShortcut("togglePalette")).toBe("Ctrl+P");
    expect(displayShortcut("openPalette")).toBe("Ctrl+K");
    expect(displayShortcut("toggleTheme")).toBe("Ctrl+Alt+T");
    expect(displayShortcut("focusSessionSearch")).toBe("Ctrl+Shift+F");
    expect(displayShortcut("escape")).toBe("Esc");
  });

  it("has unique ids", () => {
    expect(new Set(APP_SHORTCUTS.map((d) => d.id)).size).toBe(APP_SHORTCUTS.length);
  });
});

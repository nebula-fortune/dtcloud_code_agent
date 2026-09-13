import { describe, expect, it } from "vitest";
import { matchShortcut } from "@dtcloud/shared-ui/shell/shortcuts";
import { APP_SHORTCUTS, formatShortcut, PALETTE_COMMANDS, SHORTCUT_DIALOG_ROWS } from "./shortcuts";

function keyEvent(init: KeyboardEventInit): KeyboardEvent {
  return new KeyboardEvent("keydown", init);
}

describe("APP_SHORTCUTS", () => {
  it("has unique ids", () => {
    const ids = APP_SHORTCUTS.map((d) => d.id);
    expect(new Set(ids).size).toBe(ids.length);
  });

  it("matches the historical App.tsx key handling", () => {
    const match = (e: KeyboardEvent) => APP_SHORTCUTS.find((d) => matchShortcut(e, d.keys))?.id ?? null;
    expect(match(keyEvent({ key: "p", ctrlKey: true }))).toBe("quickOpenFile");
    expect(match(keyEvent({ key: "P", ctrlKey: true, shiftKey: true }))).toBe("openCommandPalette");
    expect(match(keyEvent({ key: "p", metaKey: true }))).toBe("quickOpenFile");
    expect(match(keyEvent({ key: "b", ctrlKey: true }))).toBe("toggleSidebar");
    expect(match(keyEvent({ key: "j", ctrlKey: true }))).toBe("toggleTerminal");
    expect(match(keyEvent({ key: "w", ctrlKey: true }))).toBe("closeTab");
    // 旧实现 toLowerCase 匹配，Ctrl+Shift+W 同样关 tab
    expect(match(keyEvent({ key: "W", ctrlKey: true, shiftKey: true }))).toBe("closeTabShift");
    // 裸键与无 mod 组合不触发
    expect(match(keyEvent({ key: "p" }))).toBeNull();
    // Ctrl+Shift+B 不应触发 toggleSidebar
    expect(match(keyEvent({ key: "B", ctrlKey: true, shiftKey: true }))).toBeNull();
  });
});

describe("formatShortcut", () => {
  it("renders desktop-style labels", () => {
    expect(formatShortcut("mod+p")).toBe("Ctrl+P");
    expect(formatShortcut("mod+shift+p")).toBe("Ctrl+Shift+P");
    expect(formatShortcut("mod+j")).toBe("Ctrl+J");
  });
});

describe("PALETTE_COMMANDS", () => {
  it("keeps the five commands and shows Ctrl+J for terminal", () => {
    expect(PALETTE_COMMANDS.map((c) => c.id)).toEqual(["save", "search", "terminal", "git", "shortcuts"]);
    expect(PALETTE_COMMANDS.find((c) => c.id === "terminal")?.shortcut).toBe("Ctrl+J");
    expect(PALETTE_COMMANDS.find((c) => c.id === "save")?.shortcut).toBe("Ctrl+S");
  });
});

describe("SHORTCUT_DIALOG_ROWS", () => {
  it("dedupes duplicate bindings by label and appends component-internal shortcuts", () => {
    const labels = SHORTCUT_DIALOG_ROWS.map((r) => r.labelKey);
    expect(new Set(labels).size).toBe(labels.length);
    expect(labels).toContain("shortcuts.closeTab");
    expect(labels).toContain("commandPalette.save");
    expect(labels).toContain("shortcuts.gitCommit");
  });
});

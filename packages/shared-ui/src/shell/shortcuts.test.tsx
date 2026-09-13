import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  formatShortcut,
  matchShortcut,
  useKeyboardShortcuts,
  type ShortcutDefinition,
} from "./shortcuts";

function keyEvent(init: KeyboardEventInit): KeyboardEvent {
  return new KeyboardEvent("keydown", { cancelable: true, ...init });
}

describe("formatShortcut", () => {
  it("formats mod/shift/alt modifiers", () => {
    expect(formatShortcut("mod+b")).toBe("Ctrl+B");
    expect(formatShortcut("mod+shift+p")).toBe("Ctrl+Shift+P");
    expect(formatShortcut("alt+f")).toBe("Alt+F");
  });

  it("formats escape as Esc and keeps bare keys", () => {
    expect(formatShortcut("escape")).toBe("Esc");
    expect(formatShortcut("n")).toBe("N");
  });

  it("is case-insensitive and tolerant of whitespace", () => {
    expect(formatShortcut("MOD + Shift + b")).toBe("Ctrl+Shift+B");
  });

  it("keeps multi-character keys other than escape as-is", () => {
    expect(formatShortcut("mod+enter")).toBe("Ctrl+enter");
  });
});

describe("matchShortcut", () => {
  it("matches mod as either ctrl or meta", () => {
    expect(matchShortcut(keyEvent({ key: "b", ctrlKey: true }), "mod+b")).toBe(true);
    expect(matchShortcut(keyEvent({ key: "b", metaKey: true }), "mod+b")).toBe(true);
    expect(matchShortcut(keyEvent({ key: "b" }), "mod+b")).toBe(false);
  });

  it("rejects events with unexpected modifiers", () => {
    // 声明无 mod 时，按住 ctrl/meta 不匹配
    expect(matchShortcut(keyEvent({ key: "escape", ctrlKey: true }), "escape")).toBe(false);
    // 声明无 shift 时，shift 必须未按下
    expect(matchShortcut(keyEvent({ key: "p", ctrlKey: true, shiftKey: true }), "mod+p")).toBe(
      false,
    );
  });

  it("matches combined modifiers", () => {
    expect(
      matchShortcut(keyEvent({ key: "p", ctrlKey: true, shiftKey: true }), "mod+shift+p"),
    ).toBe(true);
    expect(matchShortcut(keyEvent({ key: "p", ctrlKey: true }), "mod+shift+p")).toBe(false);
    expect(matchShortcut(keyEvent({ key: "f", altKey: true }), "alt+f")).toBe(true);
  });

  it("is case-insensitive on the key", () => {
    // shift 按住时 event.key 可能是大写
    expect(matchShortcut(keyEvent({ key: "P", ctrlKey: true, shiftKey: true }), "mod+shift+p")).toBe(
      true,
    );
    expect(matchShortcut(keyEvent({ key: "Escape" }), "escape")).toBe(true);
  });
});

const defs: readonly ShortcutDefinition[] = [
  { id: "toggleSidebar", keys: "mod+b", labelKey: "shortcut.toggleSidebar" },
  { id: "escape", keys: "escape", labelKey: "shortcut.escape" },
  { id: "bareN", keys: "n", labelKey: "shortcut.bareN" },
];

function Harness({
  handlers,
  enabled,
  withInput = false,
}: {
  handlers: Record<string, () => void>;
  enabled?: boolean;
  withInput?: boolean;
}) {
  useKeyboardShortcuts(defs, handlers, { enabled });
  return withInput ? <input data-testid="field" /> : <div />;
}

describe("useKeyboardShortcuts", () => {
  it("invokes the handler and prevents default on match", () => {
    const toggleSidebar = vi.fn();
    render(<Harness handlers={{ toggleSidebar }} />);
    const event = keyEvent({ key: "b", ctrlKey: true });
    window.dispatchEvent(event);
    expect(toggleSidebar).toHaveBeenCalledOnce();
    expect(event.defaultPrevented).toBe(true);
  });

  it("ignores unmatched keys and missing handlers", () => {
    const toggleSidebar = vi.fn();
    render(<Harness handlers={{ toggleSidebar }} />);
    window.dispatchEvent(keyEvent({ key: "x", ctrlKey: true }));
    expect(toggleSidebar).not.toHaveBeenCalled();
  });

  it("does nothing when enabled is false", () => {
    const toggleSidebar = vi.fn();
    render(<Harness handlers={{ toggleSidebar }} enabled={false} />);
    window.dispatchEvent(keyEvent({ key: "b", ctrlKey: true }));
    expect(toggleSidebar).not.toHaveBeenCalled();
  });

  it("picks up handler changes without re-binding", () => {
    const first = vi.fn();
    const second = vi.fn();
    const { rerender } = render(<Harness handlers={{ toggleSidebar: first }} />);
    rerender(<Harness handlers={{ toggleSidebar: second }} />);
    window.dispatchEvent(keyEvent({ key: "b", ctrlKey: true }));
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledOnce();
  });

  it("mod shortcuts still fire from inside inputs", () => {
    const toggleSidebar = vi.fn();
    render(<Harness handlers={{ toggleSidebar }} withInput />);
    const field = screen.getByTestId("field");
    field.focus();
    fireEvent.keyDown(field, { key: "b", ctrlKey: true });
    expect(toggleSidebar).toHaveBeenCalledOnce();
  });

  it("bare keys are not intercepted inside inputs", () => {
    const bareN = vi.fn();
    render(<Harness handlers={{ bareN }} withInput />);
    const field = screen.getByTestId("field");
    field.focus();
    fireEvent.keyDown(field, { key: "n" });
    expect(bareN).not.toHaveBeenCalled();
  });

  it("escape is exempted inside inputs (modal close depends on it)", () => {
    const escape = vi.fn();
    render(<Harness handlers={{ escape }} withInput />);
    const field = screen.getByTestId("field");
    field.focus();
    fireEvent.keyDown(field, { key: "Escape" });
    expect(escape).toHaveBeenCalledOnce();
  });

  it("bare keys fire outside editable targets", () => {
    const bareN = vi.fn();
    render(<Harness handlers={{ bareN }} />);
    window.dispatchEvent(keyEvent({ key: "n" }));
    expect(bareN).toHaveBeenCalledOnce();
  });
});

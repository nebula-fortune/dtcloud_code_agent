import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { UnsavedChangesDialog } from "./UnsavedChangesDialog";

describe("UnsavedChangesDialog", () => {
  it("offers save, discard and cancel actions", () => {
    const onResult = vi.fn();
    render(<UnsavedChangesDialog fileName="App.tsx" onResult={onResult} />);

    expect(screen.getByRole("dialog", { name: "app.unsaved.title" })).toHaveTextContent("app.unsaved.description");
    fireEvent.click(screen.getByRole("button", { name: "common.save" }));
    fireEvent.click(screen.getByRole("button", { name: "app.unsaved.discard" }));
    fireEvent.click(screen.getByRole("button", { name: "common.cancel" }));
    expect(onResult.mock.calls).toEqual([["save"], ["discard"], ["cancel"]]);
  });

  it("treats Escape as cancel", () => {
    const onResult = vi.fn();
    render(<UnsavedChangesDialog fileName="App.tsx" onResult={onResult} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onResult).toHaveBeenCalledWith("cancel");
  });

  it("restores focus after closing", () => {
    const trigger = document.createElement("button");
    document.body.appendChild(trigger);
    trigger.focus();
    const { unmount } = render(<UnsavedChangesDialog fileName="App.tsx" onResult={vi.fn()} />);

    unmount();
    expect(trigger).toHaveFocus();
    trigger.remove();
  });

  it("traps Tab focus within the dialog", () => {
    render(<UnsavedChangesDialog fileName="App.tsx" onResult={vi.fn()} />);
    const cancel = screen.getByRole("button", { name: "common.cancel" });
    const save = screen.getByRole("button", { name: "common.save" });

    // 初始焦点在主按钮（保存）上
    expect(save).toHaveFocus();
    // 末元素（保存）上 Tab → 绕回首元素（取消）
    fireEvent.keyDown(window, { key: "Tab" });
    expect(cancel).toHaveFocus();
    // 首元素上 Shift+Tab → 绕回末元素
    fireEvent.keyDown(window, { key: "Tab", shiftKey: true });
    expect(save).toHaveFocus();
  });

  it("ignores Escape while saving", () => {
    const onResult = vi.fn();
    render(<UnsavedChangesDialog fileName="App.tsx" saving onResult={onResult} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onResult).not.toHaveBeenCalled();
  });

  // Modal 原语自带遮罩点击关闭，这里视为取消（与 Esc 同语义）
  it("treats a backdrop click as cancel", () => {
    const onResult = vi.fn();
    render(<UnsavedChangesDialog fileName="App.tsx" onResult={onResult} />);
    const backdrop = screen.getByRole("dialog").parentElement as HTMLElement;
    fireEvent.click(backdrop);
    expect(onResult).toHaveBeenCalledWith("cancel");
  });

  it("ignores backdrop clicks while saving", () => {
    const onResult = vi.fn();
    render(<UnsavedChangesDialog fileName="App.tsx" saving onResult={onResult} />);
    const backdrop = screen.getByRole("dialog").parentElement as HTMLElement;
    fireEvent.click(backdrop);
    expect(onResult).not.toHaveBeenCalled();
  });
});

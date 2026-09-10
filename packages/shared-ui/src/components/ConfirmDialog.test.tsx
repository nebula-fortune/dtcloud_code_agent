import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ConfirmDialog } from "./ConfirmDialog";
import { useConfirm } from "../hooks/useConfirm";
import type { ConfirmState } from "../hooks/useConfirm";

function openState(overrides: Partial<ConfirmState> = {}): ConfirmState {
  return { open: true, message: "确认删除？", danger: true, ...overrides };
}

describe("ConfirmDialog", () => {
  it("cancels on Escape and reports the result", () => {
    const onResult = vi.fn();
    render(<ConfirmDialog state={openState()} onResult={onResult} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onResult).toHaveBeenCalledWith(false);
  });

  it("uses cancel as the safe default focus for destructive actions", () => {
    render(<ConfirmDialog state={openState()} onResult={vi.fn()} />);
    expect(screen.getByRole("button", { name: "取消" })).toHaveFocus();
  });

  it("exposes dialog semantics with the message as accessible name", () => {
    render(<ConfirmDialog state={openState()} onResult={vi.fn()} />);
    const dialog = screen.getByRole("dialog", { name: "确认删除？" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
  });

  it("renders description and item list with describedby semantics", () => {
    render(
      <ConfirmDialog
        state={openState({
          description: "以下文件将被撤销修改。",
          items: ["src/a.ts", "src/b.ts"],
        })}
        onResult={vi.fn()}
      />,
    );
    const dialog = screen.getByRole("dialog", { name: "确认删除？" });
    expect(dialog).toHaveAttribute("aria-describedby");
    expect(screen.getByText("以下文件将被撤销修改。")).toBeInTheDocument();
    expect(screen.getByText("src/a.ts")).toBeInTheDocument();
    expect(screen.getByText("src/b.ts")).toBeInTheDocument();
  });

  it("renders nothing while closed", () => {
    render(<ConfirmDialog state={{ open: false, message: "" }} onResult={vi.fn()} />);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });
});

describe("useConfirm", () => {
  it("settles a superseded pending confirm as cancelled", async () => {
    let firstResolve: ((value: boolean) => void) | undefined;
    const first = new Promise<boolean>((resolve) => { firstResolve = resolve; });
    const second = new Promise<boolean>(() => {});
    let confirmFn: ((options: { message: string }) => Promise<boolean>) | undefined;

    function Probe() {
      const { confirm } = useConfirm();
      confirmFn = confirm;
      return null;
    }
    const { rerender } = render(<Probe key="probe" />);
    void confirmFn!({ message: "第一个" }).then((value) => firstResolve?.(value));
    void confirmFn!({ message: "第二个" });
    rerender(<Probe key="probe" />);
    // 第二次 confirm 弹出时应把第一次以 false 结算，避免调用方永久挂起
    await expect(first).resolves.toBe(false);
    void second;
  });
});

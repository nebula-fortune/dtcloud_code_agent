import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { TextInputDialog } from "./TextInputDialog";

describe("TextInputDialog", () => {
  it("validates before submitting and supports Escape", async () => {
    const onSubmit = vi.fn();
    const onCancel = vi.fn();
    render(
      <TextInputDialog
        title="New file"
        label="Name"
        submitLabel="Create"
        validate={(value) => value.includes("/") ? "Invalid name" : null}
        onSubmit={onSubmit}
        onCancel={onCancel}
      />,
    );

    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "bad/name" } });
    fireEvent.click(screen.getByRole("button", { name: "Create" }));
    expect(screen.getByRole("alert")).toHaveTextContent("Invalid name");
    expect(onSubmit).not.toHaveBeenCalled();

    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "good.ts" } });
    fireEvent.click(screen.getByRole("button", { name: "Create" }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalledWith("good.ts"));

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onCancel).toHaveBeenCalledOnce();
  });

  it("moves initial focus into the input and traps Tab within the dialog", () => {
    render(<TextInputDialog title="New file" label="Name" submitLabel="Create" onSubmit={vi.fn()} onCancel={vi.fn()} />);
    const input = screen.getByRole("textbox", { name: "Name" });
    expect(input).toHaveFocus();

    const submit = screen.getByRole("button", { name: "Create" });
    // 输入空值时 submit 禁用，可聚焦序列为 input → cancel
    const cancel = screen.getByRole("button", { name: "common.cancel" });
    cancel.focus();
    fireEvent.keyDown(window, { key: "Tab" });
    expect(input).toHaveFocus();
    fireEvent.keyDown(window, { key: "Tab", shiftKey: true });
    expect(cancel).toHaveFocus();

    // 填入内容后 submit 变为可聚焦序列的末元素
    fireEvent.change(input, { target: { value: "a.ts" } });
    expect(submit).not.toBeDisabled();
    submit.focus();
    fireEvent.keyDown(window, { key: "Tab" });
    expect(input).toHaveFocus();
  });

  it("restores focus to the trigger after closing", () => {
    const trigger = document.createElement("button");
    document.body.appendChild(trigger);
    trigger.focus();
    const { unmount } = render(
      <TextInputDialog title="New file" label="Name" submitLabel="Create" onSubmit={vi.fn()} onCancel={vi.fn()} />,
    );
    unmount();
    expect(trigger).toHaveFocus();
    trigger.remove();
  });
});

import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { InputArea, type InputAreaProps } from "@dtcloud/shared-ui/components/chat/InputArea";
import { slashCommandsFor } from "@dtcloud/shared-ui/lib/slashCommands";

const COMMANDS = slashCommandsFor("desktop");

// desktop 端数据源原来是组件内直连 Tauri；上收后通过 searchFiles 注入，
// 测试直接注入假数据源（tauri 桥接适配在 ChatPanel 薄壳里）。
const searchFiles = vi.fn().mockResolvedValue(["src/App.tsx"]);

function renderInput(props: Partial<InputAreaProps> = {}) {
  return render(
    <InputArea
      onSend={vi.fn()}
      onStop={vi.fn()}
      streaming={false}
      commands={COMMANDS}
      searchFiles={searchFiles}
      {...props}
    />,
  );
}

describe("InputArea queue interaction", () => {
  it("keeps input available and exposes queue semantics while streaming", () => {
    renderInput({ streaming: true, queuedCount: 2, showQueueHint: true });

    expect(screen.getByRole("combobox")).not.toBeDisabled();
    expect(screen.getByPlaceholderText("chat.input.streamingPlaceholder")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "chat.input.stopAria" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "chat.input.enqueue" })).toHaveTextContent("2");
    expect(screen.getByRole("status")).toHaveTextContent("chat.input.queueHint");
  });

  it("submits a follow-up while streaming", () => {
    const onSend = vi.fn();
    renderInput({ onSend, streaming: true });

    fireEvent.change(screen.getByRole("combobox"), { target: { value: "继续检查测试" } });
    fireEvent.click(screen.getByRole("button", { name: "chat.input.enqueue" }));

    expect(onSend).toHaveBeenCalledWith("继续检查测试");
    expect(screen.getByRole("combobox")).toHaveValue("");
  });

  it("only suggests commands implemented by Desktop", () => {
    renderInput();

    fireEvent.change(screen.getByRole("combobox"), { target: { value: "/" } });

    expect(screen.getByText("/clear")).toBeInTheDocument();
    expect(screen.getByText("/create-module")).toBeInTheDocument();
    expect(screen.queryByText("/compact")).not.toBeInTheDocument();
    expect(screen.queryByText("/bg")).not.toBeInTheDocument();
    expect(screen.queryByText("/distill")).not.toBeInTheDocument();
  });

  it("keeps required command arguments in the input instead of submitting early", () => {
    const onSend = vi.fn();
    renderInput({ onSend, insertCommandWithArgs: true });
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "/create" } });
    fireEvent.click(screen.getByText("/create-module"));

    expect(onSend).not.toHaveBeenCalled();
    expect(screen.getByRole("combobox")).toHaveValue("/create-module ");
  });

  it("labels file reference controls with translated accessible names", async () => {
    renderInput();
    const input = screen.getByRole("combobox");

    fireEvent.change(input, { target: { value: "#App" } });
    await waitFor(() => {
      expect(screen.getByRole("option", { name: /src\/App\.tsx/ })).toBeInTheDocument();
    }, { timeout: 2000 });

    fireEvent.click(screen.getByRole("option", { name: /src\/App\.tsx/ }));

    expect(screen.getByLabelText("chat.input.referencedFilesAria")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "chat.input.removeReferenceAria" })).toBeInTheDocument();
  });
});

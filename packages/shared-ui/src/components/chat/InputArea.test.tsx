import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { InputArea, type InputAreaProps } from "./InputArea";
import { slashCommandsFor } from "../../lib/slashCommands";

const COMMANDS = slashCommandsFor("web");

function renderInput(props: Partial<InputAreaProps> = {}) {
  return render(
    <InputArea
      onSend={vi.fn()}
      onStop={vi.fn()}
      streaming={false}
      commands={COMMANDS}
      searchFiles={vi.fn().mockResolvedValue([])}
      {...props}
    />,
  );
}

describe("InputArea suggestion listbox semantics", () => {
  it("exposes collapsed combobox state by default", () => {
    renderInput();

    const input = screen.getByRole("combobox");
    expect(input).toHaveAttribute("aria-expanded", "false");
    expect(input).toHaveAttribute("aria-autocomplete", "list");
    expect(input).not.toHaveAttribute("aria-controls");
    expect(input).not.toHaveAttribute("aria-activedescendant");
  });

  it("links the slash-command listbox and follows keyboard selection", () => {
    renderInput();
    const input = screen.getByRole("combobox");

    fireEvent.change(input, { target: { value: "/" } });

    expect(input).toHaveAttribute("aria-expanded", "true");
    expect(input).toHaveAttribute("aria-controls", "chat-command-listbox");
    expect(input).toHaveAttribute("aria-activedescendant", "chat-command-option-0");
    expect(screen.getByRole("listbox", { name: "可用斜杠命令" })).toHaveAttribute(
      "id",
      "chat-command-listbox",
    );
    expect(document.getElementById("chat-command-option-0")).toHaveAttribute("aria-selected", "true");

    fireEvent.keyDown(input, { key: "ArrowDown" });

    expect(input).toHaveAttribute("aria-activedescendant", "chat-command-option-1");
    expect(document.getElementById("chat-command-option-1")).toHaveAttribute("aria-selected", "true");
  });

  it("links the file-reference listbox while an @ reference is active", async () => {
    const searchFiles = vi.fn().mockResolvedValue(["src/App.tsx", "src/App.test.tsx"]);
    renderInput({ searchFiles });
    const input = screen.getByRole("combobox");

    fireEvent.change(input, { target: { value: "@App" } });

    await waitFor(() => {
      expect(screen.getByRole("listbox", { name: "可引用文件" })).toBeInTheDocument();
    });
    expect(input).toHaveAttribute("aria-controls", "chat-file-listbox");
    expect(input).toHaveAttribute("aria-activedescendant", "chat-file-option-0");

    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(input).toHaveAttribute("aria-activedescendant", "chat-file-option-1");
  });
});

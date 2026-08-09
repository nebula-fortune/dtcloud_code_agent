import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { InputArea } from "./InputArea";

describe("InputArea queue interaction", () => {
  it("keeps input available and exposes queue semantics while streaming", () => {
    render(<InputArea onSend={vi.fn()} onStop={vi.fn()} streaming queuedCount={2} />);

    expect(screen.getByRole("textbox")).not.toBeDisabled();
    expect(screen.getByPlaceholderText("chat.input.streamingPlaceholder")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "chat.input.stopAria" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "chat.input.enqueueAria" })).toHaveTextContent("2");
    expect(screen.getByRole("status")).toHaveTextContent("chat.input.queueHint");
  });

  it("submits a follow-up while streaming", () => {
    const onSend = vi.fn();
    render(<InputArea onSend={onSend} onStop={vi.fn()} streaming />);

    fireEvent.change(screen.getByRole("textbox"), { target: { value: "继续检查测试" } });
    fireEvent.click(screen.getByRole("button", { name: "chat.input.enqueueAria" }));

    expect(onSend).toHaveBeenCalledWith("继续检查测试");
    expect(screen.getByRole("textbox")).toHaveValue("");
  });

  it("only suggests commands implemented by Desktop", () => {
    render(<InputArea onSend={vi.fn()} onStop={vi.fn()} streaming={false} />);

    fireEvent.change(screen.getByRole("textbox"), { target: { value: "/" } });

    expect(screen.getByText("/clear")).toBeInTheDocument();
    expect(screen.getByText("/create-module")).toBeInTheDocument();
    expect(screen.queryByText("/compact")).not.toBeInTheDocument();
    expect(screen.queryByText("/bg")).not.toBeInTheDocument();
    expect(screen.queryByText("/distill")).not.toBeInTheDocument();
  });

  it("keeps required command arguments in the input instead of submitting early", () => {
    const onSend = vi.fn();
    render(<InputArea onSend={onSend} onStop={vi.fn()} streaming={false} />);
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "/create" } });
    fireEvent.click(screen.getByText("/create-module"));

    expect(onSend).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox")).toHaveValue("/create-module ");
  });
});

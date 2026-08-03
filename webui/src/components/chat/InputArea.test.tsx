import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { InputArea } from "./InputArea";

describe("InputArea file context", () => {
  it("inserts a selected file path into the draft", () => {
    const props = { onSend: vi.fn(), onStop: vi.fn(), streaming: false };
    const { rerender } = render(<InputArea {...props} />);

    rerender(<InputArea {...props} draftRequest={{ id: 1, text: "请查看文件 @src/App.tsx " }} />);

    expect(screen.getByRole("textbox")).toHaveValue("请查看文件 @src/App.tsx " );
  });
});

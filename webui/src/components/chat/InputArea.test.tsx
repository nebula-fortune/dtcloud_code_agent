import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { InputArea } from "./InputArea";
import { activeFileReference, fileReferencesIn, insertFileReference, rankFilePaths } from "@dtcloud/shared-ui/lib/fileReferences";

describe("InputArea file context", () => {
  it("parses aliases, inserts spaced paths and ranks fuzzy matches", () => {
    const active = activeFileReference("检查 #fc", 6);
    expect(active).not.toBeNull();
    expect(insertFileReference("检查 #fc", active!, "src/file context.rs").text)
      .toBe("检查 #{src/file context.rs} ");
    expect(fileReferencesIn("@src/a.rs #{src/file context.rs} @src/a.rs"))
      .toEqual(["src/a.rs", "src/file context.rs"]);
    expect(rankFilePaths(["src/main.rs", "src/file_context.rs"], "fctx"))
      .toEqual(["src/file_context.rs"]);
  });

  it("inserts a selected file path into the draft", () => {
    const props = { onSend: vi.fn(), onStop: vi.fn(), streaming: false };
    const { rerender } = render(<InputArea {...props} />);

    rerender(<InputArea {...props} draftRequest={{ id: 1, text: "请查看文件 @src/App.tsx " }} />);

    expect(screen.getByRole("textbox")).toHaveValue("请查看文件 @src/App.tsx " );
  });

  it("shows invalid attachment feedback inline", () => {
    const alertSpy = vi.spyOn(window, "alert").mockImplementation(() => undefined);
    render(<InputArea onSend={vi.fn()} onStop={vi.fn()} streaming={false} />);

    const input = document.querySelector('input[type="file"]') as HTMLInputElement;
    fireEvent.change(input, { target: { files: [new File(["plain text"], "notes.txt", { type: "text/plain" })] } });

    expect(screen.getByRole("alert")).toHaveTextContent("仅支持 PNG、JPEG、GIF 或 WebP 图片");
    expect(alertSpy).not.toHaveBeenCalled();
    alertSpy.mockRestore();
  });

  it("explains why input is disabled while disconnected", () => {
    render(<InputArea onSend={vi.fn()} onStop={vi.fn()} streaming={false} connected={false} />);

    expect(screen.getByRole("textbox")).toBeDisabled();
    expect(screen.getByPlaceholderText("连接本地服务后即可开始对话")).toBeInTheDocument();
  });

  it("keeps the textarea enabled while streaming and shows the queue placeholder", () => {
    render(<InputArea onSend={vi.fn()} onStop={vi.fn()} streaming={true} connected={true} queuedCount={2} />);

    const textarea = screen.getByRole("textbox");
    expect(textarea).not.toBeDisabled();
    expect(textarea).toHaveAttribute("placeholder", "回答生成中，Enter 将消息加入队列");
    expect(screen.getByRole("button", { name: "停止生成" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "加入队列" })).toBeInTheDocument();
    expect(screen.getByText("2", { selector: ".queue-count" })).toBeInTheDocument();
    expect(screen.getByText(/已排队 2 条/)).toBeInTheDocument();
  });

  it("submits through onSend when 加入队列 is clicked while streaming", () => {
    const onSend = vi.fn();
    render(<InputArea onSend={onSend} onStop={vi.fn()} streaming={true} connected={true} />);

    fireEvent.change(screen.getByRole("textbox"), { target: { value: "follow up" } });
    fireEvent.click(screen.getByRole("button", { name: "加入队列" }));

    expect(onSend).toHaveBeenCalledWith("follow up");
  });

  it("discovers only WebUI-supported slash commands", () => {
    render(<InputArea onSend={vi.fn()} onStop={vi.fn()} streaming={false} />);
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "/" } });

    expect(screen.getByRole("listbox", { name: "可用斜杠命令" })).toBeInTheDocument();
    expect(screen.getByText("/clear")).toBeInTheDocument();
    expect(screen.getByText("/help")).toBeInTheDocument();
    expect(screen.queryByText("/compact")).not.toBeInTheDocument();
    expect(screen.queryByText("/model")).not.toBeInTheDocument();
  });
});

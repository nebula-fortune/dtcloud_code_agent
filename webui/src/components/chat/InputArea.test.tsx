import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { InputArea, type InputAreaProps } from "@dtcloud/shared-ui/components/chat/InputArea";
import { slashCommandsFor } from "@dtcloud/shared-ui/lib/slashCommands";
import { activeFileReference, fileReferencesIn, insertFileReference, rankFilePaths } from "@dtcloud/shared-ui/lib/fileReferences";

const COMMANDS = slashCommandsFor("web");
const searchFiles = vi.fn().mockResolvedValue([]);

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

describe("InputArea file context", () => {
  afterEach(() => vi.unstubAllGlobals());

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
    const { rerender } = render(
      <InputArea {...props} commands={COMMANDS} searchFiles={searchFiles} />,
    );

    rerender(
      <InputArea
        {...props}
        commands={COMMANDS}
        searchFiles={searchFiles}
        draftRequest={{ id: 1, text: "请查看文件 @src/App.tsx " }}
      />,
    );

    expect(screen.getByRole("combobox")).toHaveValue("请查看文件 @src/App.tsx " );
  });

  it("shows invalid attachment feedback inline", () => {
    const alertSpy = vi.spyOn(window, "alert").mockImplementation(() => undefined);
    renderInput();

    const input = document.querySelector('input[type="file"]') as HTMLInputElement;
    fireEvent.change(input, { target: { files: [new File(["plain text"], "notes.txt", { type: "text/plain" })] } });

    expect(screen.getByRole("alert")).toHaveTextContent("仅支持 PNG、JPEG、GIF 或 WebP 图片");
    expect(alertSpy).not.toHaveBeenCalled();
    alertSpy.mockRestore();
  });

  it("rejects images larger than the transport limit", () => {
    renderInput();
    const input = document.querySelector('input[type="file"]') as HTMLInputElement;
    const image = new File([new Uint8Array(4 * 1024 * 1024 + 1)], "large.png", { type: "image/png" });

    fireEvent.change(input, { target: { files: [image] } });

    expect(screen.getByRole("alert")).toHaveTextContent("图片过大（4.0 MiB），最大支持 4 MiB。");
    fireEvent.click(screen.getByRole("button", { name: "关闭附件提示" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("previews, removes and submits a readable image", async () => {
    class Reader {
      result: string | null = null;
      onload: null | (() => void) = null;
      onerror: null | (() => void) = null;
      readAsDataURL() {
        this.result = "data:image/png;base64,cGl4ZWw=";
        this.onload?.();
      }
    }
    vi.stubGlobal("FileReader", Reader);
    const onSend = vi.fn();
    renderInput({ onSend });
    const input = document.querySelector('input[type="file"]') as HTMLInputElement;
    const image = new File(["pixel"], "screen.png", { type: "image/png" });

    fireEvent.change(input, { target: { files: [image] } });
    await waitFor(() => expect(screen.getByText("screen.png")).toBeInTheDocument());
    fireEvent.click(screen.getByTitle("移除附件"));
    expect(screen.queryByText("screen.png")).not.toBeInTheDocument();

    fireEvent.change(input, { target: { files: [image] } });
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "describe it" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));
    expect(onSend).toHaveBeenCalledWith("data:image/png;base64,cGl4ZWw=\n\ndescribe it");
    expect(screen.queryByText("screen.png")).not.toBeInTheDocument();
  });

  it("reports file reader failures", () => {
    class BrokenReader {
      onload: null | (() => void) = null;
      onerror: null | (() => void) = null;
      readAsDataURL() { this.onerror?.(); }
    }
    vi.stubGlobal("FileReader", BrokenReader);
    renderInput();

    fireEvent.change(document.querySelector('input[type="file"]') as HTMLInputElement, {
      target: { files: [new File(["pixel"], "screen.png", { type: "image/png" })] },
    });
    expect(screen.getByRole("alert")).toHaveTextContent("图片读取失败，请重新选择。");
  });

  it("keeps draft editing available while disconnected and explains send is blocked", () => {
    renderInput({ connected: false });

    expect(screen.getByRole("combobox")).not.toBeDisabled();
    expect(screen.getByPlaceholderText("连接本地服务后即可开始对话")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "发送" })).toBeDisabled();
  });

  it("keeps the textarea enabled while streaming and shows the queue placeholder", () => {
    renderInput({ streaming: true, connected: true, queuedCount: 2 });

    const textarea = screen.getByRole("combobox");
    expect(textarea).not.toBeDisabled();
    expect(textarea).toHaveAttribute("placeholder", "回答生成中，Enter 将消息加入队列");
    expect(screen.getByRole("button", { name: "停止生成" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "加入队列" })).toBeInTheDocument();
    expect(screen.getByText("2", { selector: ".queue-count" })).toBeInTheDocument();
    expect(screen.getByText(/已排队 2 条/)).toBeInTheDocument();
  });

  it("submits through onSend when 加入队列 is clicked while streaming", () => {
    const onSend = vi.fn();
    renderInput({ onSend, streaming: true, connected: true });

    fireEvent.change(screen.getByRole("combobox"), { target: { value: "follow up" } });
    fireEvent.click(screen.getByRole("button", { name: "加入队列" }));

    expect(onSend).toHaveBeenCalledWith("follow up");
  });

  it("discovers only WebUI-supported slash commands", () => {
    renderInput();
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "/" } });

    expect(screen.getByRole("listbox", { name: "可用斜杠命令" })).toBeInTheDocument();
    expect(screen.getByText("/clear")).toBeInTheDocument();
    expect(screen.getByText("/help")).toBeInTheDocument();
    expect(screen.queryByText("/compact")).not.toBeInTheDocument();
    expect(screen.queryByText("/model")).not.toBeInTheDocument();
  });
});

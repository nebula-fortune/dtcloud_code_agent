import { useState, useRef, useEffect, useCallback } from "react";
import { Icon } from "../common/Icons";

interface Props {
  onSend: (text: string) => void;
  onStop: () => void;
  streaming: boolean;
  draftRequest?: { id: number; text: string } | null;
}

/// Maximum file size for drag-and-drop attachments: 4 MiB. Past this the
/// `FileReader.readAsDataURL` produces a base64 string that would blow up
/// the SSE chunk size and (more importantly) the LLM context window. The
/// server-side `read_image` tool has the same 4 MiB cap; keeping the two
/// limits aligned means a user who tries to send a 10 MiB screenshot
/// gets a clear "too big" message instead of a silent 413 from the
/// provider.
const MAX_ATTACHMENT_BYTES = 4 * 1024 * 1024;

/// One dropped file, ready to be inserted into the prompt. The text
/// representation is the `data:` URL produced by `readAsDataURL` — the
/// format the agent's `read_image` tool already understands.
interface Attachment {
  name: string;
  size: number;
  /// `data:image/png;base64,...` — the same shape as
  /// `dtcode /image <path>` produces, so the agent's image-handling
  /// code doesn't need a new code path.
  dataUrl: string;
}

export function InputArea({ onSend, onStop, streaming, draftRequest }: Props) {
  const [text, setText] = useState("");
  const [attachment, setAttachment] = useState<Attachment | null>(null);
  const [isDragOver, setIsDragOver] = useState(false);
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    const ta = textareaRef.current;
    if (!ta) return;
    ta.style.height = "auto";
    ta.style.height = Math.min(ta.scrollHeight, 200) + "px";
  }, [text]);

  useEffect(() => {
    if (!draftRequest) return;
    setText((current) => current ? `${current.trimEnd()}\n${draftRequest.text}` : draftRequest.text);
    requestAnimationFrame(() => textareaRef.current?.focus());
  }, [draftRequest]);

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (streaming) return;
    let payload = text.trim();
    if (attachment) {
      // The leading `data:` URL is the same shape as a `/image` slash
      // command's output, so the agent's `read_image` / image-handling
      // logic treats it as a normal image attachment.
      payload = payload
        ? `${attachment.dataUrl}\n\n${payload}`
        : attachment.dataUrl;
      setAttachment(null);
    }
    if (payload) {
      onSend(payload);
      setText("");
    }
  };

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      handleSubmit(e);
    }
  };

  /// Convert a dropped File to an Attachment and stash it in state. Rejects
  /// oversize files (the constant above) and non-image MIME types — the
  /// current agent only understands image attachments.
  const ingestFile = useCallback((file: File) => {
    if (file.size > MAX_ATTACHMENT_BYTES) {
      const mb = (file.size / 1024 / 1024).toFixed(1);
      alert(`文件太大 (${mb} MiB)，最大 ${MAX_ATTACHMENT_BYTES / 1024 / 1024} MiB`);
      return;
    }
    if (!file.type.startsWith("image/")) {
      alert(`仅支持图片文件 (PNG/JPEG/GIF/WebP); 收到: ${file.type || "未知类型"}`);
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      const dataUrl = String(reader.result ?? "");
      if (!dataUrl.startsWith("data:")) {
        alert("文件读取失败");
        return;
      }
      setAttachment({ name: file.name, size: file.size, dataUrl });
    };
    reader.onerror = () => alert("文件读取失败");
    reader.readAsDataURL(file);
  }, []);

  const handleDragOver = useCallback((e: React.DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
    if (!isDragOver) setIsDragOver(true);
  }, [isDragOver]);

  const handleDragLeave = useCallback((e: React.DragEvent) => {
    // Only clear on leave when the cursor truly exits the form (not when
    // it crosses into a child element — `relatedTarget` is null when
    // leaving the window entirely).
    e.preventDefault();
    e.stopPropagation();
    if (e.currentTarget === e.target) setIsDragOver(false);
  }, []);

  const handleDrop = useCallback((e: React.DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
    setIsDragOver(false);
    const file = e.dataTransfer.files[0];
    if (file) ingestFile(file);
  }, [ingestFile]);

  return (
    <form
      onSubmit={handleSubmit}
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
      className={`flex flex-col gap-2 p-3 bg-surface border-t border-border shrink-0 transition-colors ${
        isDragOver ? "ring-2 ring-primary" : ""
      }`}
    >
      {attachment && (
        <div className="flex items-center gap-2 px-3 py-1.5 bg-base border border-border rounded text-xs">
          <Icon name="image" size={14} className="text-primary shrink-0" />
          <span className="truncate flex-1 text-content">{attachment.name}</span>
          <span className="text-muted shrink-0">
            {(attachment.size / 1024).toFixed(1)} KB
          </span>
          <button
            type="button"
            onClick={() => setAttachment(null)}
            className="text-muted hover:text-danger shrink-0"
            title="移除附件"
          >
            ✕
          </button>
        </div>
      )}
      <div className="flex gap-2">
        <textarea
          ref={textareaRef}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={handleKeyDown}
          placeholder="输入消息... (Shift+Enter 换行, 拖入图片附加)"
          disabled={streaming}
          rows={1}
          className="flex-1 px-4 py-2.5 bg-base border border-border rounded text-content text-sm outline-none focus:border-primary transition-colors disabled:opacity-50 resize-none min-h-[40px] max-h-[200px]"
        />
        {streaming ? (
          <button
            type="button"
            onClick={onStop}
            className="px-4 py-2.5 text-white rounded text-sm font-medium transition-colors shrink-0 flex items-center gap-1.5"
            style={{ background: "var(--color-danger)" }}
          >
            <Icon name="stop" size={16} />
            停止
          </button>
        ) : (
          <button
            type="submit"
            disabled={!text.trim() && !attachment}
            className="px-4 py-2.5 text-white rounded text-sm font-medium transition-colors disabled:opacity-50 disabled:cursor-not-allowed shrink-0 flex items-center gap-1.5"
            style={{ background: "var(--color-primary)" }}
          >
            <Icon name="send" size={16} />
            发送
          </button>
        )}
      </div>
    </form>
  );
}

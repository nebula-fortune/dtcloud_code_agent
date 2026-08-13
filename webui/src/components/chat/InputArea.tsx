import { useState, useRef, useEffect, useCallback, useMemo } from "react";
import { useTranslation } from "react-i18next";
import { slashCommandDescription, slashCommandsFor } from "@dtcloud/shared-ui/lib/slashCommands";
import {
  activeFileReference,
  fileReferencesIn,
  insertFileReference,
  loadRecentFileReferences,
  rankFilePaths,
  rememberFileReference,
  removeFileReference,
} from "@dtcloud/shared-ui/lib/fileReferences";
import { Icon } from "../common/Icons";

interface Props {
  onSend: (text: string) => void;
  onStop: () => void;
  streaming: boolean;
  draftRequest?: { id: number; text: string } | null;
  connected?: boolean;
  queuedCount?: number;
}

/// Maximum file size for drag-and-drop attachments: 4 MiB. Past this the
/// `FileReader.readAsDataURL` produces a base64 string that would blow up
/// the SSE chunk size and (more importantly) the LLM context window. The
/// server-side `read_image` tool has the same 4 MiB cap; keeping the two
/// limits aligned means a user who tries to send a 10 MiB screenshot
/// gets a clear "too big" message instead of a silent 413 from the
/// provider.
const MAX_ATTACHMENT_BYTES = 4 * 1024 * 1024;
const COMMANDS = slashCommandsFor("web");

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

export function InputArea({ onSend, onStop, streaming, draftRequest, connected = true, queuedCount = 0 }: Props) {
  const { t, i18n } = useTranslation();
  const [text, setText] = useState("");
  const [attachment, setAttachment] = useState<Attachment | null>(null);
  const [isDragOver, setIsDragOver] = useState(false);
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const [showCommands, setShowCommands] = useState(false);
  const [selectedCommand, setSelectedCommand] = useState(0);
  const [cursor, setCursor] = useState(0);
  const [fileCandidates, setFileCandidates] = useState<string[]>([]);
  const [selectedFile, setSelectedFile] = useState(0);
  const [recentFiles, setRecentFiles] = useState<string[]>(loadRecentFileReferences);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const commandListRef = useRef<HTMLDivElement>(null);
  const activeReference = useMemo(() => activeFileReference(text, cursor), [cursor, text]);
  const referencedFiles = useMemo(() => fileReferencesIn(text), [text]);

  const filteredCommands = useMemo(() => {
    if (!text.startsWith("/")) return [];
    const query = text.toLowerCase();
    return COMMANDS.filter((command) => command.name.includes(query)
      || command.aliases.some((alias) => alias.includes(query))
      || command.descriptionZh.toLowerCase().includes(query));
  }, [text]);

  useEffect(() => {
    setShowCommands(!activeReference && text.startsWith("/") && filteredCommands.length > 0);
    setSelectedCommand(0);
  }, [activeReference, filteredCommands.length, text]);

  useEffect(() => {
    if (!activeReference) {
      setFileCandidates([]);
      return;
    }
    setSelectedFile(0);
    if (!activeReference.query) {
      setFileCandidates(recentFiles);
      return;
    }
    const controller = new AbortController();
    fetch(`/api/files/search?q=${encodeURIComponent(activeReference.query)}`, {
      credentials: "same-origin",
      signal: controller.signal,
    })
      .then((response) => response.ok ? response.json() : Promise.reject(new Error(t("input.fileSearchError"))))
      .then((data: { results?: string[] }) => {
        setFileCandidates(rankFilePaths(data.results ?? [], activeReference.query));
      })
      .catch((error: unknown) => {
        if (!(error instanceof DOMException && error.name === "AbortError")) setFileCandidates([]);
      });
    return () => controller.abort();
  }, [activeReference, recentFiles, t]);

  useEffect(() => {
    if (!showCommands || !commandListRef.current) return;
    const selected = commandListRef.current.children[selectedCommand] as HTMLElement | undefined;
    selected?.scrollIntoView?.({ block: "nearest" });
  }, [selectedCommand, showCommands]);

  useEffect(() => {
    const ta = textareaRef.current;
    if (!ta) return;
    ta.style.height = "auto";
    ta.style.height = Math.min(ta.scrollHeight, 200) + "px";
  }, [text]);

  useEffect(() => {
    if (!draftRequest) return;
    setText((current) => {
      const next = current ? `${current.trimEnd()}\n${draftRequest.text}` : draftRequest.text;
      setCursor(next.length);
      return next;
    });
    requestAnimationFrame(() => textareaRef.current?.focus());
  }, [draftRequest]);

  const chooseFile = (path: string) => {
    if (!activeReference) return;
    const next = insertFileReference(text, activeReference, path);
    setText(next.text);
    setCursor(next.cursor);
    setRecentFiles(rememberFileReference(path));
    setFileCandidates([]);
    requestAnimationFrame(() => {
      textareaRef.current?.focus();
      textareaRef.current?.setSelectionRange(next.cursor, next.cursor);
    });
  };

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!connected) return;
    // Note: `streaming` is intentionally NOT a hard gate here. While a turn
    // is in flight, the submission flows through `useChat.send`, which
    // detects `streaming=true` and enqueues the payload instead of starting
    // a parallel SSE session. The textarea + attachment still clear on
    // submit so the user can keep composing the next message.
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
      setCursor(0);
      setShowCommands(false);
    }
  };

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (activeReference && fileCandidates.length > 0) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const direction = e.key === "ArrowDown" ? 1 : -1;
        setSelectedFile((current) => (current + direction + fileCandidates.length) % fileCandidates.length);
        return;
      }
      if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey)) {
        e.preventDefault();
        const path = fileCandidates[selectedFile];
        if (path) chooseFile(path);
        return;
      }
      if (e.key === "Escape") {
        setFileCandidates([]);
        return;
      }
    }
    if (showCommands) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const direction = e.key === "ArrowDown" ? 1 : -1;
        setSelectedCommand((current) => (current + direction + filteredCommands.length) % filteredCommands.length);
        return;
      }
      if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey)) {
        e.preventDefault();
        const command = filteredCommands[selectedCommand];
        if (command) {
          onSend(command.name);
          setText("");
          setShowCommands(false);
        }
        return;
      }
      if (e.key === "Escape") {
        setShowCommands(false);
        return;
      }
    }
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
      setAttachmentError(t("input.imageTooLarge", { size: mb, max: MAX_ATTACHMENT_BYTES / 1024 / 1024 }));
      return;
    }
    if (!file.type.startsWith("image/")) {
      setAttachmentError(t("input.imageType"));
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      const dataUrl = String(reader.result ?? "");
      if (!dataUrl.startsWith("data:")) {
        setAttachmentError(t("input.imageRead"));
        return;
      }
      setAttachmentError(null);
      setAttachment({ name: file.name, size: file.size, dataUrl });
    };
    reader.onerror = () => setAttachmentError(t("input.imageRead"));
    reader.readAsDataURL(file);
  }, [t]);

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
      className={`chat-composer relative mx-auto mb-3 flex shrink-0 flex-col gap-2 rounded-lg border border-border-2 bg-surface p-2 shadow-[var(--shadow-md)] transition-colors ${
        isDragOver ? "ring-2 ring-primary" : ""
      }`}
    >
      {showCommands && (
        <div ref={commandListRef} className="command-suggestions" role="listbox" aria-label={t("input.commands")}>
          {filteredCommands.map((command, index) => (
            <button
              key={command.name}
              type="button"
              role="option"
              aria-selected={index === selectedCommand}
              onClick={() => {
                onSend(command.name);
                setText("");
                setShowCommands(false);
              }}
              className={index === selectedCommand ? "is-selected" : ""}
            >
              <span className="command-name">{command.name}</span>
              <span>{slashCommandDescription(command, i18n.language === "en-US" ? "en-US" : "zh-CN")}</span>
            </button>
          ))}
        </div>
      )}
      {activeReference && fileCandidates.length > 0 && (
        <div className="command-suggestions file-suggestions" role="listbox" aria-label={t("input.files")}>
          {fileCandidates.map((path, index) => (
            <button
              key={path}
              type="button"
              role="option"
              aria-selected={index === selectedFile}
              className={index === selectedFile ? "is-selected" : ""}
              onClick={() => chooseFile(path)}
            >
              <span className="command-name">{activeReference.marker}</span>
              <span className="truncate" title={path}>{path}</span>
            </button>
          ))}
        </div>
      )}
      {attachmentError && (
        <div className="input-inline-error" role="alert">
          <Icon name="alert" size={14} />
          <span>{attachmentError}</span>
          <button type="button" onClick={() => setAttachmentError(null)} aria-label={t("input.closeAttachmentNotice")}>
            <Icon name="close" size={13} />
          </button>
        </div>
      )}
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
            title={t("input.removeAttachment")}
          >
            ✕
          </button>
        </div>
      )}
      {referencedFiles.length > 0 && (
        <div className="context-file-chips" aria-label={t("input.referencedFiles")}>
          {referencedFiles.map((path) => (
            <span key={path} className="context-file-chip" title={path}>
              <Icon name="file" size={13} />
              <span>{path}</span>
              <button type="button" aria-label={t("input.removeFile", { path })} onClick={() => setText((current) => removeFileReference(current, path))}>
                <Icon name="close" size={12} />
              </button>
            </span>
          ))}
        </div>
      )}
      <div className="flex items-end gap-2">
        <input
          ref={fileInputRef}
          type="file"
          accept="image/png,image/jpeg,image/gif,image/webp"
          aria-label={t("input.addImage")}
          className="sr-only"
          tabIndex={-1}
          onChange={(event) => {
            const file = event.target.files?.[0];
            if (file) ingestFile(file);
            event.target.value = "";
          }}
        />
        <button
          type="button"
          className="attachment-button"
          onClick={() => fileInputRef.current?.click()}
          disabled={!connected}
          title={t("input.addImage")}
          aria-label={t("input.addImage")}
        >
          <Icon name="image" size={18} />
        </button>
        <textarea
          ref={textareaRef}
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            setCursor(e.target.selectionStart ?? e.target.value.length);
          }}
          onClick={(e) => setCursor(e.currentTarget.selectionStart ?? text.length)}
          onKeyUp={(e) => setCursor(e.currentTarget.selectionStart ?? text.length)}
          onKeyDown={handleKeyDown}
          placeholder={
            connected
              ? streaming
                ? t("input.streamingPlaceholder")
                : t("input.placeholder")
              : t("input.offlinePlaceholder")
          }
          disabled={!connected}
          rows={1}
          className="min-h-10 max-h-[200px] min-w-0 flex-1 resize-none border-0 bg-transparent px-1 py-2.5 text-sm text-content-1 outline-none placeholder:text-content-3 disabled:opacity-50"
        />
        {streaming && (
          <button
            type="button"
            onClick={onStop}
            className="w-10 h-10 text-danger border border-danger/50 rounded transition-colors shrink-0 grid place-items-center hover:bg-danger/10"
            title={t("input.stop")}
            aria-label={t("input.stop")}
          >
            <Icon name="stop" size={16} />
          </button>
        )}
        <button
          type="submit"
          disabled={!connected || (!text.trim() && !attachment)}
          className="relative grid h-10 w-10 shrink-0 place-items-center rounded-md bg-brand text-white transition-colors hover:bg-brand-hover disabled:cursor-not-allowed disabled:opacity-40"
          aria-label={t(streaming ? "input.queue" : "input.send")}
          title={t(streaming ? "input.queue" : "input.send")}
        >
          <Icon name={streaming ? "clock" : "send"} size={16} />
          {streaming && queuedCount > 0 && (
            <>
              <span className="queue-count absolute -right-1 -top-1" aria-hidden="true">{queuedCount}</span>
              <span className="sr-only">{t("input.queuedCount", { count: queuedCount })}</span>
            </>
          )}
        </button>
      </div>
    </form>
  );
}

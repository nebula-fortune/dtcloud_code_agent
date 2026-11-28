import { useState, useRef, useEffect, useCallback, useMemo } from "react";
import { useTranslation } from "react-i18next";
import {
  slashCommandDescription,
  type SlashCommandDefinition,
} from "../../lib/slashCommands";
import {
  activeFileReference,
  fileReferencesIn,
  insertFileReference,
  loadRecentFileReferences,
  rankFilePaths,
  rememberFileReference,
  removeFileReference,
} from "../../lib/fileReferences";
import { Icon } from "../Icons";

export interface InputAreaProps {
  onSend: (text: string) => void;
  onStop: () => void;
  streaming: boolean;
  /** 外部草稿注入（webui 侧栏"插入上下文"）；desktop 不传。 */
  draftRequest?: { id: number; text: string } | null;
  /** 连接态（webui SSE 断线禁用输入）；desktop 省略即始终可用。 */
  connected?: boolean;
  queuedCount?: number;
  /**
   * `@`/`#` 文件引用的数据源，端侧注入：
   * webui 走 `/api/files/search`，desktop 走 Tauri 文件索引。
   * 返回的候选路径由本组件统一 rankFilePaths 排序。
   */
  searchFiles: (query: string, signal: AbortSignal) => Promise<string[]>;
  /** 斜杠命令集（slashCommandsFor("web" | "desktop")），由端侧选择。 */
  commands: SlashCommandDefinition[];
  /**
   * desktop 行为：选中带必填参数（usage 含 `<`）的命令时，把 "cmd " 留在
   * 输入框继续补参，而不是直接发送。webui 一律直接发送。
   */
  insertCommandWithArgs?: boolean;
  /** desktop：streaming 时在输入框下方渲染可见的排队提示行（role=status）。 */
  showQueueHint?: boolean;
  /**
   * 「下一步建议」（对标 MiniMax Code prompt suggestions）：turn 结束且
   * 输入为空时灰显为占位文本，Tab 整句填入；打字即失效（父组件负责清）。
   * null/undefined = 无建议。建议由端侧规则引擎生成，组件只负责展示与接受。
   */
  suggestion?: string | null;
  /** 清除当前建议（输入编辑 / 提交时由父组件传入 setter）。 */
  onSuggestionConsumed?: () => void;
}

/// Maximum file size for drag-and-drop attachments: 4 MiB. Past this the
/// `FileReader.readAsDataURL` produces a base64 string that would blow up
/// the SSE chunk size and (more importantly) the LLM context window. The
/// server-side `read_image` tool has the same 4 MiB cap; keeping the two
/// limits aligned means a user who tries to send a 10 MiB screenshot
/// gets a clear "too big" message instead of a silent 413 from the
/// provider.
const MAX_ATTACHMENT_BYTES = 4 * 1024 * 1024;

/// 单条消息最多附带的图片数。每张最大 4 MiB，转成 base64 后约 5.3 MiB；
/// 再多张会同时撑爆 provider 请求体和上下文窗口，所以在 UI 层先拦住。
const MAX_ATTACHMENTS = 4;

/// Debounce for the `@`/`#` file-reference search: every keystroke rebuilds
/// `activeReference`, which resets the timer below — the request only goes
/// out after typing pauses for this long. Matches the desktop
/// CommandPalette's 200ms minus a bit, since chat typing cadence is faster.
const FILE_SEARCH_DEBOUNCE_MS = 150;

/// One dropped file, ready to be inserted into the prompt. The text
/// representation is the `data:` URL produced by `readAsDataURL` — the
/// format the agent's `read_image` tool already understands.
interface Attachment {
  /// 列表内稳定的 key：同名截图可重复添加，不能用 name 做 key。
  id: number;
  name: string;
  size: number;
  /// `data:image/png;base64,...` — the same shape as
  /// `dtcode /image <path>` produces, so the agent's image-handling
  /// code doesn't need a new code path.
  dataUrl: string;
}

export function InputArea({
  onSend,
  onStop,
  streaming,
  draftRequest,
  connected = true,
  queuedCount = 0,
  searchFiles,
  commands,
  insertCommandWithArgs = false,
  showQueueHint = false,
  suggestion = null,
  onSuggestionConsumed,
}: InputAreaProps) {
  const { t, i18n } = useTranslation();
  const [text, setText] = useState("");
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  const [isDragOver, setIsDragOver] = useState(false);
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const [showCommands, setShowCommands] = useState(false);
  const [selectedCommand, setSelectedCommand] = useState(0);
  const [cursor, setCursor] = useState(0);
  const [fileCandidates, setFileCandidates] = useState<string[]>([]);
  const [fileSearching, setFileSearching] = useState(false);
  const [selectedFile, setSelectedFile] = useState(0);
  const [recentFiles, setRecentFiles] = useState<string[]>(loadRecentFileReferences);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const commandListRef = useRef<HTMLDivElement>(null);
  const attachmentSeq = useRef(0);
  const activeReference = useMemo(() => activeFileReference(text, cursor), [cursor, text]);
  const referencedFiles = useMemo(() => fileReferencesIn(text), [text]);
  const language = i18n.language === "en-US" ? "en-US" : "zh-CN";
  /** 文件引用建议列表是否可见（渲染条件与 combobox aria-expanded 共用）。搜索中
   *（无候选但请求在途）也保持展开，让读屏用户感知到正在搜索。 */
  const fileSuggestionsVisible = activeReference !== null && (fileSearching || fileCandidates.length > 0);

  // 用翻译后的描述做匹配，中英输入都能命中命令。
  const filteredCommands = useMemo(() => {
    if (!text.startsWith("/")) return [];
    const query = text.toLowerCase();
    return commands.filter((command) => command.name.includes(query)
      || command.aliases.some((alias) => alias.includes(query))
      || slashCommandDescription(command, language).toLowerCase().includes(query));
  }, [commands, language, text]);

  useEffect(() => {
    setShowCommands(!activeReference && text.startsWith("/") && filteredCommands.length > 0);
    setSelectedCommand(0);
  }, [activeReference, filteredCommands.length, text]);

  // 文件引用搜索：150ms 防抖（对齐 desktop CommandPalette 范式）——每个按键重置
  // 计时器，仅当停顿≥150ms 才发请求；AbortController 取消过期请求。空 query
  //（刚输入 @/#）不搜后端、同步回退最近引用，不进入搜索态。activeReference
  // 对象随每个按键重建，正是防抖的触发源，直接整对象进依赖。
  useEffect(() => {
    if (!activeReference) {
      setFileCandidates([]);
      setFileSearching(false);
      return;
    }
    setSelectedFile(0);
    if (!activeReference.query) {
      setFileCandidates(recentFiles);
      setFileSearching(false);
      return;
    }
    const controller = new AbortController();
    setFileSearching(true);
    const timer = window.setTimeout(() => {
      searchFiles(activeReference.query, controller.signal)
        .then((paths) => {
          if (!controller.signal.aborted) {
            setFileCandidates(rankFilePaths(paths, activeReference.query));
            setFileSearching(false);
          }
        })
        .catch(() => {
          if (!controller.signal.aborted) {
            setFileCandidates([]);
            setFileSearching(false);
          }
        });
    }, FILE_SEARCH_DEBOUNCE_MS);
    return () => {
      window.clearTimeout(timer);
      controller.abort();
    };
  }, [activeReference, recentFiles, searchFiles]);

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

  const selectCommand = (command: SlashCommandDefinition) => {
    // 断线与 handleSubmit 一致：只允许继续编辑草稿，不派发任何发送。
    if (!connected) return;
    // desktop 分叉：带必填参数的命令先留在输入框补参，不直接发送。
    if (insertCommandWithArgs && command.usage.includes("<")) {
      setText(`${command.name} `);
      setShowCommands(false);
      requestAnimationFrame(() => textareaRef.current?.focus());
      return;
    }
    onSend(command.name);
    setText("");
    setCursor(0);
    setShowCommands(false);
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
    if (attachments.length > 0) {
      // 多个 `data:` URL 与文本用空行分隔：与 `/image` 命令输出同形，agent 的
      // `read_image` / 图片处理逻辑无需区分单图还是多图。
      payload = [...attachments.map((item) => item.dataUrl), payload]
        .filter(Boolean)
        .join("\n\n");
      setAttachments([]);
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
        setFileSearching(false);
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
        if (command) selectCommand(command);
        return;
      }
      if (e.key === "Escape") {
        setShowCommands(false);
        return;
      }
    }
    // 「下一步建议」：仅空输入 + 有建议时，Tab 整句填入（对标 MiniMax
    // Code）。打字路径（onChange）已由父组件清建议；这里拦 Tab 防止它
    // 冒泡成焦点移动。
    if (
      suggestion &&
      !text &&
      !streaming &&
      e.key === "Tab" &&
      !e.shiftKey &&
      !e.nativeEvent.isComposing
    ) {
      e.preventDefault();
      onSuggestionConsumed?.();
      const target = e.currentTarget;
      setText(suggestion);
      // 值经受控更新后把光标放到句尾（下一帧）。
      requestAnimationFrame(() => {
        if (target instanceof HTMLTextAreaElement) {
          target.selectionStart = target.selectionEnd = suggestion.length;
          target.focus();
        }
      });
      return;
    }
    // Enter 提交：必须排除 IME 合成态（中文/日文输入法选词的 Enter），
    // 否则拼音选词会被当成发送消息，输入框被提前清空。
    // isComposing 为 true 表示用户正在用输入法组词；keyCode 229 是老式浏览器兜底。
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing && e.keyCode !== 229) {
      e.preventDefault();
      handleSubmit(e);
    }
  };

  /// Convert dropped / pasted / picked Files into Attachments. Rejects files
  /// over the size cap (above), non-image MIME types, and anything past the
  /// per-message count cap; valid files in the same batch still go through so
  /// one bad file doesn't discard the good ones.
  const ingestFiles = useCallback((files: File[]) => {
    if (files.length === 0) return;
    let error: string | null = null;
    let slots = Math.max(0, MAX_ATTACHMENTS - attachments.length);
    const accepted: File[] = [];
    for (const file of files) {
      if (file.size > MAX_ATTACHMENT_BYTES) {
        const mb = (file.size / 1024 / 1024).toFixed(1);
        error ??= t("chat.input.imageTooLarge", { size: mb, max: MAX_ATTACHMENT_BYTES / 1024 / 1024 });
      } else if (!file.type.startsWith("image/")) {
        error ??= t("chat.input.imageType");
      } else if (slots === 0) {
        error ??= t("chat.input.imageCountLimit", { max: MAX_ATTACHMENTS });
      } else {
        slots -= 1;
        accepted.push(file);
      }
    }
    if (error) setAttachmentError(error);
    for (const file of accepted) {
      const reader = new FileReader();
      reader.onload = () => {
        const dataUrl = String(reader.result ?? "");
        if (!dataUrl.startsWith("data:")) {
          setAttachmentError(t("chat.input.imageRead"));
          return;
        }
        // 同批里有被拒文件时保留错误提示，避免合法文件读取完成把它盖掉。
        if (!error) setAttachmentError(null);
        const id = ++attachmentSeq.current;
        setAttachments((current) => [
          ...current,
          { id, name: file.name || "image.png", size: file.size, dataUrl },
        ]);
      };
      reader.onerror = () => setAttachmentError(t("chat.input.imageRead"));
      reader.readAsDataURL(file);
    }
  }, [attachments.length, t]);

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
    ingestFiles(Array.from(e.dataTransfer.files));
  }, [ingestFiles]);

  /// 截图直接粘贴（Ctrl+V / Cmd+V）。只有携带图片文件的剪贴板才拦截默认
  /// 行为，纯文本粘贴仍由 textarea 原生处理。
  const handlePaste = useCallback((e: React.ClipboardEvent<HTMLTextAreaElement>) => {
    const clipboard = e.clipboardData;
    if (!clipboard) return;
    const files = Array.from(clipboard.items)
      .filter((item) => item.kind === "file" && item.type.startsWith("image/"))
      .map((item) => item.getAsFile())
      .filter((file): file is File => file !== null);
    if (files.length === 0) return;
    e.preventDefault();
    ingestFiles(files);
  }, [ingestFiles]);

  return (
    <>
    <form
      onSubmit={handleSubmit}
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
      className={`chat-composer relative mx-auto mb-3 flex shrink-0 flex-col gap-2 rounded-lg border border-border-2 bg-surface p-2 shadow-[var(--shadow-md)] transition-colors ${
        isDragOver ? "ring-2 ring-brand" : ""
      }`}
    >
      {/* 附件列表没有 live 语义：粘贴/选择/移除后靠这条常驻区域播报数量。 */}
      <span className="sr-only" aria-live="polite" aria-atomic="true">
        {attachments.length > 0 ? t("chat.input.attachmentsStatus", { count: attachments.length }) : ""}
      </span>
      {showCommands && (
        <div ref={commandListRef} id="chat-command-listbox" className="command-suggestions" role="listbox" aria-label={t("chat.input.commands")}>
          {filteredCommands.map((command, index) => (
            <button
              key={command.name}
              id={`chat-command-option-${index}`}
              type="button"
              role="option"
              tabIndex={-1}
              aria-selected={index === selectedCommand}
              onClick={() => selectCommand(command)}
              className={index === selectedCommand ? "is-selected" : ""}
            >
              <span className="command-name">{command.name}</span>
              <span>{slashCommandDescription(command, language)}</span>
            </button>
          ))}
        </div>
      )}
      {fileSuggestionsVisible && (
        <div id="chat-file-listbox" className="command-suggestions file-suggestions" role="listbox" aria-label={t("chat.input.referenceListAria")}>
          {fileCandidates.map((path, index) => (
            <button
              key={path}
              id={`chat-file-option-${index}`}
              type="button"
              role="option"
              tabIndex={-1}
              aria-selected={index === selectedFile}
              className={index === selectedFile ? "is-selected" : ""}
              onClick={() => chooseFile(path)}
            >
              <span className="command-name">{activeReference.marker}</span>
              <span className="truncate" title={path}>{path}</span>
            </button>
          ))}
          {fileSearching && (
            <div className="px-3 py-1.5 text-xs text-content-3" role="status">
              {t("chat.input.fileSearching")}
            </div>
          )}
        </div>
      )}
      {attachmentError && (
        <div className="input-inline-error" role="alert">
          <Icon name="alert" size={14} />
          <span>{attachmentError}</span>
          <button type="button" onClick={() => setAttachmentError(null)} aria-label={t("chat.input.closeAttachmentNotice")}>
            <Icon name="close" size={13} />
          </button>
        </div>
      )}
      {attachments.length > 0 && (
        <div className="attachment-list flex flex-col gap-1">
          {attachments.map((item) => (
            <div key={item.id} className="flex items-center gap-2 px-3 py-1.5 bg-base border border-border-1 rounded text-xs">
              <img
                src={item.dataUrl}
                alt=""
                aria-hidden="true"
                className="attachment-thumb h-8 w-8 shrink-0 rounded object-cover border border-border-1"
              />
              <span className="truncate flex-1 text-content-1" title={item.name}>{item.name}</span>
              <span className="text-content-3 shrink-0">
                {(item.size / 1024).toFixed(1)} KB
              </span>
              <button
                type="button"
                onClick={() => setAttachments((current) => current.filter((entry) => entry.id !== item.id))}
                className="text-content-3 hover:text-danger shrink-0"
                title={t("chat.input.removeAttachment")}
                aria-label={t("chat.input.removeAttachment")}
              >
                <Icon name="close" size={13} />
              </button>
            </div>
          ))}
        </div>
      )}
      {referencedFiles.length > 0 && (
        <div className="context-file-chips" aria-label={t("chat.input.referencedFilesAria")}>
          {referencedFiles.map((path) => (
            <span key={path} className="context-file-chip" title={path}>
              <Icon name="file" size={13} />
              <span>{path}</span>
              <button type="button" aria-label={t("chat.input.removeReferenceAria", { path })} onClick={() => setText((current) => removeFileReference(current, path))}>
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
          multiple
          // 读屏入口是旁边的可见按钮；隐藏 input 不再暴露同名 label（避免读两遍）。
          aria-hidden="true"
          className="sr-only"
          tabIndex={-1}
          onChange={(event) => {
            ingestFiles(Array.from(event.target.files ?? []));
            event.target.value = "";
          }}
        />
        <button
          type="button"
          className="attachment-button"
          onClick={() => fileInputRef.current?.click()}
          title={t("chat.input.addImage")}
          aria-label={t("chat.input.addImage")}
        >
          <Icon name="image" size={18} />
        </button>
        <textarea
          ref={textareaRef}
          value={text}
          onChange={(e) => {
            // 打字即失效「下一步建议」（对齐 TUI / MiniMax 语义）。
            if (suggestion) onSuggestionConsumed?.();
            setText(e.target.value);
            setCursor(e.target.selectionStart ?? e.target.value.length);
          }}
          onClick={(e) => setCursor(e.currentTarget.selectionStart ?? text.length)}
          onKeyUp={(e) => setCursor(e.currentTarget.selectionStart ?? text.length)}
          onKeyDown={handleKeyDown}
          onPaste={handlePaste}
          role="combobox"
          aria-label={t("chat.input.aria")}
          aria-autocomplete="list"
          aria-expanded={showCommands || fileSuggestionsVisible}
          aria-controls={
            showCommands
              ? "chat-command-listbox"
              : fileSuggestionsVisible
                ? "chat-file-listbox"
                : undefined
          }
          aria-activedescendant={
            showCommands
              ? `chat-command-option-${selectedCommand}`
              : fileSuggestionsVisible && fileCandidates.length > 0
                ? `chat-file-option-${selectedFile}`
                : undefined
          }
          placeholder={
            !connected
              ? t("chat.input.offlinePlaceholder")
              : streaming
                ? t("chat.input.streamingPlaceholder")
                : suggestion && !text
                  ? `${suggestion}  ⇥Tab 填入`
                  : t("chat.input.placeholder")
          }
          rows={1}
          className="min-h-10 max-h-[200px] min-w-0 flex-1 resize-none border-0 bg-transparent px-1 py-2.5 text-sm text-content-1 outline-none placeholder:text-content-3"
        />
        {streaming && (
          <button
            type="button"
            onClick={onStop}
            className="w-10 h-10 text-danger border border-danger/50 rounded transition-colors shrink-0 grid place-items-center hover:bg-danger/10"
            title={t("chat.input.stopAria")}
            aria-label={t("chat.input.stopAria")}
          >
            <Icon name="stop" size={16} />
          </button>
        )}
        <button
          type="submit"
          disabled={!connected || (!text.trim() && attachments.length === 0)}
          className="relative grid h-10 w-10 shrink-0 place-items-center rounded-md bg-brand text-white transition-colors hover:bg-brand-hover disabled:cursor-not-allowed disabled:opacity-40"
          aria-label={t(streaming ? "chat.input.enqueue" : "chat.input.send")}
          title={t(streaming ? "chat.input.enqueue" : "chat.input.send")}
        >
          <Icon name={streaming ? "clock" : "send"} size={16} />
          {streaming && queuedCount > 0 && (
            <>
              <span className="queue-count absolute -right-1 -top-1" aria-hidden="true">{queuedCount}</span>
              <span className="sr-only">{t("chat.input.queuedCount", { count: queuedCount })}</span>
            </>
          )}
        </button>
      </div>
    </form>
    {showQueueHint && streaming && (
      <div className="px-3 pb-2 text-right text-xs text-content-3" role="status">
        {t("chat.input.queueHint", { count: queuedCount })}
      </div>
    )}
    </>
  );
}

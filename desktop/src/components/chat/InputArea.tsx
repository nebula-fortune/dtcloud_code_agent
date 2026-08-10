import { useState, useRef, useEffect, useMemo } from "react";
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
import { Icon, type IconName } from "../common/Icons";
import { tauriGetProjectPath, tauriSearchFiles } from "../../lib/tauri";

interface Props {
  onSend: (text: string) => void;
  onStop: () => void;
  streaming: boolean;
  queuedCount?: number;
}

const COMMANDS = slashCommandsFor("desktop");

function commandIcon(name: string): IconName {
  if (name === "/clear") return "trash";
  if (name === "/help") return "helpCircle";
  if (name === "/webui") return "browser";
  if (name.includes("module")) return "dtcloud";
  return "settings";
}

export function InputArea({ onSend, onStop, streaming, queuedCount = 0 }: Props) {
  const { t, i18n } = useTranslation();
  const [text, setText] = useState("");
  const [showCommands, setShowCommands] = useState(false);
  const [selectedIdx, setSelectedIdx] = useState(0);
  const [cursor, setCursor] = useState(0);
  const [fileCandidates, setFileCandidates] = useState<string[]>([]);
  const [selectedFile, setSelectedFile] = useState(0);
  const [recentFiles, setRecentFiles] = useState<string[]>(loadRecentFileReferences);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const commandListRef = useRef<HTMLDivElement>(null);
  const activeReference = useMemo(() => activeFileReference(text, cursor), [cursor, text]);
  const referencedFiles = useMemo(() => fileReferencesIn(text), [text]);

  useEffect(() => {
    const ta = textareaRef.current;
    if (!ta) return;
    ta.style.height = "auto";
    ta.style.height = Math.min(ta.scrollHeight, 200) + "px";
  }, [text]);

  // Filter commands based on input（用翻译后的 desc 做匹配）
  const filteredCommands = useMemo(() => {
    if (!text.startsWith("/")) return [];
    const query = text.toLowerCase();
    return COMMANDS.filter(
      (cmd) => cmd.name.includes(query)
        || cmd.aliases.some((alias) => alias.includes(query))
        || slashCommandDescription(cmd, i18n.language).toLowerCase().includes(query)
    );
  }, [i18n.language, text]);

  useEffect(() => {
    setShowCommands(!activeReference && text.startsWith("/") && filteredCommands.length > 0);
    setSelectedIdx(0);
  }, [activeReference, text, filteredCommands.length]);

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
    let cancelled = false;
    tauriGetProjectPath()
      .then(async (root) => ({ root, nodes: await tauriSearchFiles(root, activeReference.query) }))
      .then(({ root, nodes }) => {
        if (cancelled) return;
        const prefix = root.replaceAll("\\", "/").replace(/\/$/, "") + "/";
        const paths = nodes.map((node) => {
          const path = node.path.replaceAll("\\", "/");
          return path.startsWith(prefix) ? path.slice(prefix.length) : path;
        });
        setFileCandidates(rankFilePaths(paths, activeReference.query));
      })
      .catch(() => { if (!cancelled) setFileCandidates([]); });
    return () => { cancelled = true; };
  }, [activeReference, recentFiles]);

  // Scroll selected command into view
  useEffect(() => {
    if (!showCommands || !commandListRef.current) return;
    const el = commandListRef.current.children[selectedIdx] as HTMLElement;
    el?.scrollIntoView?.({ block: "nearest" });
  }, [selectedIdx, showCommands]);

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (text.trim()) {
      onSend(text.trim());
      setText("");
      setCursor(0);
      setShowCommands(false);
    }
  };

  const handleFileSelect = (path: string) => {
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

  const handleCommandSelect = (cmd: (typeof COMMANDS)[number]) => {
    if (cmd.usage.includes("<")) {
      setText(`${cmd.name} `);
      setShowCommands(false);
      requestAnimationFrame(() => textareaRef.current?.focus());
      return;
    }
    onSend(cmd.name);
    setText("");
    setShowCommands(false);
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
        if (path) handleFileSelect(path);
        return;
      }
      if (e.key === "Escape") {
        setFileCandidates([]);
        return;
      }
    }
    if (showCommands) {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setSelectedIdx((i) => (i + 1) % filteredCommands.length);
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setSelectedIdx((i) => (i - 1 + filteredCommands.length) % filteredCommands.length);
        return;
      }
      if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey)) {
        e.preventDefault();
        const cmd = filteredCommands[selectedIdx];
        if (cmd) handleCommandSelect(cmd);
        return;
      }
      if (e.key === "Escape") {
        setShowCommands(false);
        return;
      }
    }

    // Enter 提交：必须排除 IME 合成态（中文/日文输入法选词的 Enter），
    // 否则拼音选词会被当成发送消息，输入框被提前清空。
    // isComposing 为 true 表示用户正在用输入法组词；keyCode 229 是老式浏览器兜底。
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing && e.keyCode !== 229) {
      e.preventDefault();
      handleSubmit(e);
    }
  };

  return (
    <div className="relative">
      {/* Command palette */}
      {showCommands && (
        <div
          ref={commandListRef}
          className="absolute bottom-full left-2 right-2 z-50 mb-1 max-h-60 overflow-y-auto overflow-x-hidden rounded-md border border-border bg-surface shadow-[var(--shadow-md)]"
        >
          {filteredCommands.map((cmd, i) => (
            <button
              key={cmd.name}
              onClick={() => handleCommandSelect(cmd)}
              className={`w-full px-3 py-2 flex items-center gap-3 text-left transition-colors ${
                i === selectedIdx
                  ? "bg-surface-3 text-content"
                  : "text-muted hover:bg-surface-3 hover:text-content"
              }`}
            >
              <Icon name={commandIcon(cmd.name)} size={14} className="shrink-0" />
              <div className="min-w-0">
                <div className="text-sm font-medium">{cmd.name}</div>
                <div className="text-xs text-muted truncate">
                  {slashCommandDescription(cmd, i18n.language)}
                </div>
              </div>
            </button>
          ))}
        </div>
      )}
      {activeReference && fileCandidates.length > 0 && (
        <div className="absolute bottom-full left-2 right-2 z-50 mb-1 max-h-60 overflow-y-auto overflow-x-hidden rounded-md border border-border bg-surface shadow-[var(--shadow-md)]" role="listbox" aria-label={t("chat.input.referenceListAria")}>
          {fileCandidates.map((path, index) => (
            <button
              key={path}
              type="button"
              role="option"
              aria-selected={index === selectedFile}
              onClick={() => handleFileSelect(path)}
              className={`w-full px-3 py-2 flex items-center gap-3 text-left transition-colors ${index === selectedFile ? "bg-surface-3 text-content" : "text-muted hover:bg-surface-3 hover:text-content"}`}
            >
              <Icon name="file" size={14} className="shrink-0 text-primary" />
              <span className="truncate text-sm" title={path}>{path}</span>
            </button>
          ))}
        </div>
      )}

      <form
        onSubmit={handleSubmit}
        className="flex shrink-0 flex-wrap gap-2 border-t border-border bg-surface-2 p-2"
      >
        {referencedFiles.length > 0 && (
          <div className="flex w-full flex-wrap gap-1.5" role="list" aria-label={t("chat.input.referencedFilesAria")}>
            {referencedFiles.map((path) => (
              <span key={path} role="listitem" className="inline-flex max-w-80 items-center gap-1.5 rounded border border-border bg-base px-2 py-1 text-xs text-muted" title={path}>
                <Icon name="file" size={13} className="shrink-0" />
                <span className="truncate">{path}</span>
                <button type="button" className="shrink-0 hover:text-danger" aria-label={t("chat.input.removeReferenceAria", { path })} onClick={() => setText((current) => removeFileReference(current, path))}>
                  <Icon name="close" size={12} />
                </button>
              </span>
            ))}
          </div>
        )}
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
          placeholder={streaming ? t("chat.input.streamingPlaceholder") : t("chat.input.placeholder")}
          rows={1}
          className="min-h-[40px] max-h-[200px] flex-1 resize-none rounded-md border border-border bg-base px-3 py-2.5 text-sm text-content outline-none transition-colors focus:border-primary disabled:opacity-50"
        />
        {streaming && (
          <button
            type="button"
            onClick={onStop}
            aria-label={t("chat.input.stopAria")}
            title={t("chat.input.stopAria")}
            className="grid h-10 w-10 shrink-0 place-items-center rounded-md border border-danger/50 text-danger hover:bg-danger/10"
          >
            <Icon name="stop" size={16} />
          </button>
        )}
        <button
          type="submit"
          disabled={!text.trim()}
          aria-label={streaming ? t("chat.input.enqueueAria") : t("chat.input.sendAria")}
          title={streaming ? t("chat.input.enqueueAria") : t("chat.input.sendAria")}
          className="relative grid h-10 w-10 shrink-0 place-items-center rounded-md bg-primary text-white hover:bg-[var(--color-primary-hover)] disabled:cursor-not-allowed disabled:opacity-40"
        >
          <Icon name={streaming ? "clock" : "send"} size={16} />
          {streaming && queuedCount > 0 && (
            <span className="absolute inline-grid min-w-[18px] h-[18px] translate-x-3 -translate-y-3 place-items-center rounded-full bg-danger px-1 text-[10px]" aria-hidden="true">
              {queuedCount}
            </span>
          )}
        </button>
      </form>
      {streaming && (
        <div className="px-3 pb-2 text-right text-[10px] text-muted" role="status">
          {t("chat.input.queueHint", { count: queuedCount })}
        </div>
      )}
    </div>
  );
}

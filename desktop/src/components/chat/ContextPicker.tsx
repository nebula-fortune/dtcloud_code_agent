import { useState, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { tauriSearchFiles, tauriGetProjectPath } from "../../lib/tauri";
import type { FileNode } from "../../types";

interface Props {
  onSelect: (path: string) => void;
  onClose: () => void;
}

export function ContextPicker({ onSelect, onClose }: Props) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<FileNode[]>([]);
  const [selectedIdx, setSelectedIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const rootPathRef = useRef("");

  useEffect(() => {
    inputRef.current?.focus();
    tauriGetProjectPath().then((p) => {
      rootPathRef.current = p;
      tauriSearchFiles(p, "").then(setResults).catch(() => {});
    });
  }, []);

  useEffect(() => {
    if (!query) return;
    const timer = setTimeout(() => {
      if (rootPathRef.current) {
        tauriSearchFiles(rootPathRef.current, query)
          .then(setResults)
          .catch(() => {});
      }
    }, 200);
    return () => clearTimeout(timer);
  }, [query]);

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setSelectedIdx((prev) => Math.min(prev + 1, results.length - 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setSelectedIdx((prev) => Math.max(prev - 1, 0));
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (results[selectedIdx]) {
        onSelect(results[selectedIdx].path);
        onClose();
      }
    } else if (e.key === "Escape") {
      onClose();
    }
  };

  return (
    <div className="absolute bottom-full left-0 right-0 mb-2 bg-surface border border-border rounded shadow-md max-h-64 overflow-hidden flex flex-col z-50">
      <input
        ref={inputRef}
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        onKeyDown={handleKeyDown}
        placeholder={t("contextPicker.placeholder")}
        className="px-3 py-2 bg-base border-b border-border text-sm text-content outline-none"
      />
      <div className="flex-1 overflow-y-auto">
        {results.slice(0, 50).map((file, i) => (
          <div
            key={file.path}
            onClick={() => {
              onSelect(file.path);
              onClose();
            }}
            className={`px-3 py-1.5 text-sm cursor-pointer truncate ${
              i === selectedIdx ? "bg-surface-3" : "hover:bg-surface-2"
            }`}
          >
            {file.path}
          </div>
        ))}
        {results.length === 0 && (
          <div className="px-3 py-4 text-center text-xs text-muted">{t("contextPicker.empty")}</div>
        )}
      </div>
    </div>
  );
}

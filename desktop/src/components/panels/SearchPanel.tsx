import { useState, useEffect, useMemo, useRef } from "react";
import { useTranslation } from "react-i18next";
import type { ReactNode } from "react";
import { tauriGlobalSearch, tauriGetProjectPath } from "../../lib/tauri";
import { joinPath } from "../../lib/path";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { PanelHeader } from "./PanelPrimitives";
import type { SearchResult } from "../../types";

function highlightMatch(text: string, query: string, caseSensitive: boolean): ReactNode {
  if (!query.trim()) return text;
  const flags = caseSensitive ? "g" : "gi";
  try {
    const escaped = query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const regex = new RegExp(`(${escaped})`, flags);
    const parts = text.split(regex);
    return parts.map((part, i) => {
      const isMatch = caseSensitive ? part === query : part.toLowerCase() === query.toLowerCase();
      return isMatch ? (
        <mark key={i} style={{ background: "var(--color-primary-light)", color: "var(--color-primary)", borderRadius: "2px", padding: "0 1px" }}>{part}</mark>
      ) : (
        part
      );
    });
  } catch {
    return text;
  }
}

interface SearchPanelProps {
  onFileOpen?: (path: string, line: number, column: number) => void;
}

export function SearchPanel({ onFileOpen }: SearchPanelProps) {
  const { t } = useTranslation();
  const searchFailedMessage = t("search.failed");
  const MAX_RESULTS = 500;
  const [query, setQuery] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [regexMode, setRegexMode] = useState(false);
  const [results, setResults] = useState<SearchResult[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [focusedResultIndex, setFocusedResultIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const resultRefs = useRef<Array<HTMLDivElement | null>>([]);
  // rootPath 用 state：就绪后会触发搜索 effect 重跑，避免"用户在 rootPath 拿到前输入永远无结果"
  const [rootPath, setRootPath] = useState("");

  const visibleResults = results.slice(0, MAX_RESULTS);
  const truncated = results.length > MAX_RESULTS;

  // 渲染层按文件分组；ref/焦点仍用扁平全局索引，键盘导航与 Enter 打开逻辑不受影响
  const groupedResults = useMemo(() => {
    const groups: Array<{ file: string; items: Array<{ result: SearchResult; index: number }> }> = [];
    const byFile = new Map<string, { file: string; items: Array<{ result: SearchResult; index: number }> }>();
    visibleResults.forEach((result, index) => {
      let group = byFile.get(result.file);
      if (!group) {
        group = { file: result.file, items: [] };
        byFile.set(result.file, group);
        groups.push(group);
      }
      group.items.push({ result, index });
    });
    return groups;
  }, [visibleResults]);

  useEffect(() => {
    setFocusedResultIndex((index) => Math.min(index, Math.max(visibleResults.length - 1, 0)));
  }, [visibleResults.length]);

  useEffect(() => {
    tauriGetProjectPath().then(setRootPath).catch(() => {});
  }, []);

  // debounce 用 ref 持有 timer（之前每次渲染新建 debounce 实例，旧 timer
  // 永远清不掉，等于没防抖）；reqSeq 防止慢的旧响应覆盖新结果。
  const searchTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const reqSeq = useRef(0);

  const clearSearch = () => {
    reqSeq.current += 1;
    if (searchTimer.current) clearTimeout(searchTimer.current);
    setQuery("");
    setResults([]);
    setError(null);
    setLoading(false);
    setFocusedResultIndex(0);
    inputRef.current?.focus();
  };

  useEffect(() => {
    if (searchTimer.current) clearTimeout(searchTimer.current);
    const seq = ++reqSeq.current;
    setError(null);
    if (!query.trim() || !rootPath) {
      setResults([]);
      setLoading(false);
      return undefined;
    }
    setResults([]);
    setLoading(true);
    searchTimer.current = setTimeout(() => {
      tauriGlobalSearch(rootPath, query, caseSensitive, regexMode)
        .then((res) => {
          if (seq === reqSeq.current) {
            setResults(res);
            setError(null);
          }
        })
        .catch((reason: unknown) => {
          if (seq === reqSeq.current) {
            setResults([]);
            setError(reason instanceof Error ? reason.message : searchFailedMessage);
          }
        })
        .finally(() => {
          if (seq === reqSeq.current) setLoading(false);
        });
    }, 300);
    return () => {
      if (searchTimer.current) clearTimeout(searchTimer.current);
    };
  }, [query, caseSensitive, regexMode, rootPath, searchFailedMessage]);

  return (
    <div className="flex flex-col h-full">
      <PanelHeader icon="search" title={t("search.title")} />
      <div className="p-2 border-b border-border shrink-0 space-y-2">
        <div className="flex items-center gap-1">
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setFocusedResultIndex(0);
            }}
            onKeyDown={(e) => {
              // Enter 跳进结果列表（第一项），之后靠方向键/结果行内 Enter 导航
              if (e.key === "Enter" && !e.nativeEvent.isComposing && visibleResults.length > 0) {
                e.preventDefault();
                setFocusedResultIndex(0);
                resultRefs.current[0]?.focus();
              }
            }}
            placeholder={t("search.placeholder")}
            aria-label={t("search.placeholder")}
            className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary"
          />
          {loading && <Icon name="loading" size={16} className="animate-spin text-muted" />}
          {query && (
            <button
              type="button"
              onClick={clearSearch}
              aria-label={t("search.clear")}
              title={t("search.clear")}
              className="grid h-7 w-7 shrink-0 place-items-center rounded text-muted hover:bg-surface-2 hover:text-content"
            >
              <Icon name="close" size={14} />
            </button>
          )}
        </div>
        {error && <p className="text-xs text-danger" role="alert">{error}</p>}
        <div className="flex items-center gap-2 text-xs">
          <button
            onClick={() => setCaseSensitive(!caseSensitive)}
            aria-label={t("search.matchCase")}
            aria-pressed={caseSensitive}
            title={t("search.matchCase")}
            className={`px-2 py-0.5 rounded ${caseSensitive ? "bg-surface-3 text-content" : "text-muted"}`}
          >
            Aa
          </button>
          <button
            onClick={() => setRegexMode(!regexMode)}
            aria-label={t("search.useRegex")}
            aria-pressed={regexMode}
            title={t("search.useRegex")}
            className={`px-2 py-0.5 rounded ${regexMode ? "bg-surface-3 text-content" : "text-muted"}`}
          >
            .*
          </button>
          {results.length > 0 && (
            <span className="text-muted ml-auto">
              {t("search.results", { count: results.length })}{truncated && t("search.truncated")}
            </span>
          )}
        </div>
      </div>

      <div className="flex-1 overflow-y-auto">
        {groupedResults.map((group) => (
          <div key={group.file}>
            <div className="flex items-center gap-2 border-y border-border/60 bg-surface-2 px-3 py-1 sticky top-0 z-10">
              <span className="min-w-0 flex-1 truncate font-mono text-xs text-muted" title={group.file}>{group.file}</span>
              <span className="shrink-0 rounded-full px-1.5 text-[10px] text-muted/80">{group.items.length}</span>
            </div>
            {group.items.map(({ result, index }) => (
              <div
                key={`${result.file}:${result.line}:${result.column}`}
                ref={(element) => { resultRefs.current[index] = element; }}
                className={`px-3 py-2 hover:bg-surface-2 border-b border-border/50 ${onFileOpen ? "cursor-pointer" : ""}`}
                role={onFileOpen ? "button" : undefined}
                // 分组后行内只展示行号，完整 file:line 放进 accessible name
                aria-label={`${result.file}:${result.line}`}
                tabIndex={onFileOpen ? (index === focusedResultIndex ? 0 : -1) : undefined}
                onFocus={() => setFocusedResultIndex(index)}
                onClick={() => onFileOpen?.(joinPath(rootPath, result.file), result.line, result.column)}
                onKeyDown={(event) => {
                  if (onFileOpen && ["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
                    const nextIndex = event.key === "Home"
                      ? 0
                      : event.key === "End"
                        ? visibleResults.length - 1
                        : event.key === "ArrowDown"
                          ? Math.min(index + 1, visibleResults.length - 1)
                          : Math.max(index - 1, 0);
                    event.preventDefault();
                    setFocusedResultIndex(nextIndex);
                    resultRefs.current[nextIndex]?.focus();
                    return;
                  }
                  if (onFileOpen && (event.key === "Enter" || event.key === " ")) {
                    event.preventDefault();
                    onFileOpen(joinPath(rootPath, result.file), result.line, result.column);
                  }
                }}
              >
                <div className="text-xs text-muted">:{result.line}</div>
                <div className="mt-0.5 truncate font-mono text-sm text-content-2">{highlightMatch(result.text.trim(), query, caseSensitive)}</div>
              </div>
            ))}
          </div>
        ))}
        {!loading && !error && results.length === 0 && query.trim() && rootPath && (
          <p className="text-xs text-muted text-center mt-4">{t("search.noResults")}</p>
        )}
      </div>
    </div>
  );
}

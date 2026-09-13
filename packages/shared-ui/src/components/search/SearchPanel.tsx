import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { groupSearchResults, matchSegments } from "../../lib/searchGrouping";
import type { SearchResult } from "../../types/search";
import { Icon } from "../Icons";
import { useToast } from "../Toast";

/**
 * 行级内容搜索传输层：webui 走 HTTP（serve `/api/search`），desktop 走 Tauri
 * `global_search` 命令。signal 用于防抖取消在途请求；实现方需把 AbortError
 * 原样抛出（面板据此跳过错误展示）。
 */
export interface SearchTransport {
  search(
    query: string,
    options: { caseSensitive?: boolean; regexMode?: boolean },
    signal?: AbortSignal,
  ): Promise<SearchResult[]>;
}

const DEFAULT_LIMIT = 200;
const DEFAULT_DEBOUNCE_MS = 300;

/** 命中片段 <mark> 高亮（切分逻辑在 shared-ui matchSegments，正则模式修复在内） */
function Highlighted({ text, query, caseSensitive, regexMode }: {
  text: string; query: string; caseSensitive: boolean; regexMode: boolean;
}) {
  return (
    <>
      {matchSegments(text, query, { caseSensitive, regexMode }).map((segment, i) =>
        segment.match ? (
          <mark key={i} style={{ background: "var(--color-primary-light)", color: "var(--color-primary)", borderRadius: "2px", padding: "0 1px" }}>{segment.text}</mark>
        ) : (
          <span key={i}>{segment.text}</span>
        ))}
    </>
  );
}

export interface SearchPanelProps {
  transport: SearchTransport;
  /** 渲染条数上限，超出显示截断提示；默认 200。 */
  limit?: number;
  /** 点击结果后回调命中的文件路径（webui 用于插入对话上下文）。 */
  onInsertContext?: (path: string) => void;
  /**
   * 提供时点击结果改调它（desktop 用于跳编辑器定位），不再复制路径、
   * 不弹 toast、也不调 onInsertContext；不提供时保持复制 file:line 的默认行为。
   */
  onOpenResult?: (result: SearchResult) => void;
  /** 是否在输入框右侧显示清空按钮（desktop 现有 UX）；默认 false。 */
  showClearButton?: boolean;
  /** 输入防抖毫秒数；默认 300，测试可调 0。 */
  debounceMs?: number;
}

/** 行级内容搜索：分组展示 + 高亮 + 键盘导航；点击结果复制 file:line 定位。 */
export function SearchPanel({ transport, limit = DEFAULT_LIMIT, onInsertContext, onOpenResult, showClearButton = false, debounceMs = DEFAULT_DEBOUNCE_MS }: SearchPanelProps) {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [query, setQuery] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [regexMode, setRegexMode] = useState(false);
  const [results, setResults] = useState<SearchResult[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [focusedIndex, setFocusedIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const rowRefs = useRef<Array<HTMLDivElement | null>>([]);

  const visibleResults = results.slice(0, limit);
  const truncated = results.length > limit;

  // 渲染层按文件分组；ref/焦点仍用扁平全局索引，键盘导航不受分组影响
  const grouped = useMemo(() => groupSearchResults(visibleResults), [visibleResults]);

  useEffect(() => {
    setFocusedIndex((index) => Math.min(index, Math.max(visibleResults.length - 1, 0)));
  }, [visibleResults.length]);

  useEffect(() => {
    const value = query.trim();
    const controller = new AbortController();
    // 键入即同步进入 loading：否则防抖窗口内 loading=false 且旧结果为空时会闪"无结果"
    if (value) setLoading(true);
    const timer = window.setTimeout(async () => {
      if (!value) { setResults([]); setLoading(false); setError(null); return; }
      setError(null);
      try {
        setResults(await transport.search(value, { caseSensitive, regexMode }, controller.signal));
      } catch (requestError) {
        if ((requestError as Error).name !== "AbortError") {
          setResults([]);
          setError(requestError instanceof Error ? requestError.message : t("sidebarPanel.searchFailed"));
        }
      } finally {
        if (!controller.signal.aborted) setLoading(false);
      }
    }, debounceMs);
    return () => { window.clearTimeout(timer); controller.abort(); };
  }, [query, caseSensitive, regexMode, transport, debounceMs, t]);

  const copyLocation = async (result: SearchResult) => {
    const location = `${result.file}:${result.line}`;
    try {
      await navigator.clipboard.writeText(location);
      toast(t("sidebarPanel.searchCopied", { location }), "success");
    } catch {
      toast(location, "info");
    }
    onInsertContext?.(result.file);
  };

  // 结果激活入口：端提供 onOpenResult（跳编辑器）时走端逻辑，否则复制定位。
  const activateResult = (result: SearchResult) => {
    if (onOpenResult) {
      onOpenResult(result);
      return;
    }
    void copyLocation(result);
  };

  const clearSearch = () => {
    setQuery("");
    setResults([]);
    setError(null);
    setLoading(false);
    setFocusedIndex(0);
    inputRef.current?.focus();
  };

  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">{t("panel.search")}</h3>
      <div className="flex items-center gap-1">
        <input
          ref={inputRef}
          value={query}
          onChange={(event) => { setQuery(event.target.value); setFocusedIndex(0); }}
          onKeyDown={(event) => {
            // Enter 跳进结果列表（第一项），之后靠方向键/结果行内 Enter 导航
            if (event.key === "Enter" && !event.nativeEvent.isComposing && visibleResults.length > 0) {
              event.preventDefault();
              setFocusedIndex(0);
              rowRefs.current[0]?.focus();
            }
          }}
          placeholder={t("sidebarPanel.searchPlaceholder")}
          aria-label={t("sidebarPanel.searchLabel")}
          className="min-w-0 flex-1 px-2 py-1.5 bg-base border border-border-1 rounded text-sm text-content outline-none focus:border-brand transition-colors"
        />
        {loading && (
          <>
            <Icon name="loading" size={16} className="animate-spin text-content-4" />
            <span className="sr-only" role="status">{t("common.loading")}</span>
          </>
        )}
        {showClearButton && query && (
          <button
            type="button"
            onClick={clearSearch}
            aria-label={t("sidebarPanel.searchClear")}
            title={t("sidebarPanel.searchClear")}
            className="grid h-7 w-7 shrink-0 place-items-center rounded text-content-4 hover:bg-surface-2 hover:text-content"
          >
            <Icon name="close" size={14} />
          </button>
        )}
      </div>
      <div className="mt-2 flex items-center gap-2 text-xs">
        <button
          type="button"
          onClick={() => setCaseSensitive(!caseSensitive)}
          aria-label={t("sidebarPanel.searchCase")}
          aria-pressed={caseSensitive}
          title={t("sidebarPanel.searchCase")}
          className={`rounded px-2 py-0.5 ${caseSensitive ? "bg-surface-3 text-content" : "text-content-4"}`}
        >
          Aa
        </button>
        <button
          type="button"
          onClick={() => setRegexMode(!regexMode)}
          aria-label={t("sidebarPanel.searchRegex")}
          aria-pressed={regexMode}
          title={t("sidebarPanel.searchRegex")}
          className={`rounded px-2 py-0.5 ${regexMode ? "bg-surface-3 text-content" : "text-content-4"}`}
        >
          .*
        </button>
        {results.length > 0 && (
          <span className="ml-auto text-content-4">
            {t("sidebarPanel.searchResultCount", { count: results.length })}{truncated ? t("sidebarPanel.searchTruncated", { limit }) : ""}
          </span>
        )}
      </div>
      {error && <p className="mt-2 text-xs text-danger" role="alert">{error}</p>}

      <div className="mt-2">
        {grouped.map((group) => (
          <div key={group.file}>
            <div className="sticky top-0 z-10 flex items-center gap-2 border-y border-border/60 bg-surface-2 px-2 py-1">
              <span className="min-w-0 flex-1 truncate font-mono text-xs text-content-4" title={group.file}>{group.file}</span>
              <span className="shrink-0 rounded-full px-1.5 text-[10px] text-content-4/80">{group.items.length}</span>
            </div>
            {group.items.map(({ result, index }) => (
              <div
                key={`${result.file}:${result.line}:${result.column}`}
                ref={(element) => { rowRefs.current[index] = element; }}
                className="cursor-pointer border-b border-border/40 px-2 py-1.5 hover:bg-surface-2"
                role="button"
                aria-label={`${result.file}:${result.line}`}
                tabIndex={index === focusedIndex ? 0 : -1}
                onFocus={() => setFocusedIndex(index)}
                onClick={() => activateResult(result)}
                onKeyDown={(event) => {
                  if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
                    const nextIndex = event.key === "Home"
                      ? 0
                      : event.key === "End"
                        ? visibleResults.length - 1
                        : event.key === "ArrowDown"
                          ? Math.min(index + 1, visibleResults.length - 1)
                          : Math.max(index - 1, 0);
                    event.preventDefault();
                    setFocusedIndex(nextIndex);
                    rowRefs.current[nextIndex]?.focus();
                    return;
                  }
                  if (event.key === "Enter" || event.key === " ") {
                    event.preventDefault();
                    activateResult(result);
                  }
                }}
              >
                <div className="text-xs text-content-4">:{result.line}</div>
                <div className="mt-0.5 truncate font-mono text-sm text-content-2" title={result.text.trim()}>
                  <Highlighted text={result.text.trim()} query={query.trim()} caseSensitive={caseSensitive} regexMode={regexMode} />
                </div>
              </div>
            ))}
          </div>
        ))}
        {!loading && !error && query.trim() && results.length === 0 && (
          <p className="mt-3 text-center text-xs text-content-4">{t("sidebarPanel.noResults")}</p>
        )}
        {!loading && !error && !query.trim() && (
          <p className="mt-3 text-center text-xs text-content-4">{t("sidebarPanel.searchHint")}</p>
        )}
      </div>
    </div>
  );
}

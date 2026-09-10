import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { groupSearchResults, matchSegments } from "@dtcloud/shared-ui/lib/searchGrouping";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { useToast } from "@dtcloud/shared-ui/components/Toast";
import { searchProjectContent } from "../../lib/panelApi";
import type { SearchResult } from "@dtcloud/shared-ui/types/search";

const MAX_RESULTS = 200;
const DEBOUNCE_MS = 300;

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

interface SearchPanelProps {
  onInsertContext?: (path: string) => void;
}

/** 行级内容搜索：分组展示 + 高亮 + 键盘导航；点击结果复制 file:line 定位。 */
export function SearchPanel({ onInsertContext }: SearchPanelProps) {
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

  const visibleResults = results.slice(0, MAX_RESULTS);
  const truncated = results.length > MAX_RESULTS;

  // 渲染层按文件分组；ref/焦点仍用扁平全局索引，键盘导航不受分组影响
  const grouped = useMemo(() => groupSearchResults(visibleResults), [visibleResults]);

  useEffect(() => {
    setFocusedIndex((index) => Math.min(index, Math.max(visibleResults.length - 1, 0)));
  }, [visibleResults.length]);

  useEffect(() => {
    const value = query.trim();
    const controller = new AbortController();
    const timer = window.setTimeout(async () => {
      if (!value) { setResults([]); setLoading(false); setError(null); return; }
      setLoading(true);
      setError(null);
      try {
        setResults(await searchProjectContent(value, { caseSensitive, regexMode }, controller.signal));
      } catch (requestError) {
        if ((requestError as Error).name !== "AbortError") {
          setResults([]);
          setError(requestError instanceof Error ? requestError.message : t("sidebarPanel.searchFailed"));
        }
      } finally {
        if (!controller.signal.aborted) setLoading(false);
      }
    }, DEBOUNCE_MS);
    return () => { window.clearTimeout(timer); controller.abort(); };
  }, [query, caseSensitive, regexMode, t]);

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
        {loading && <Icon name="loading" size={16} className="animate-spin text-content-4" />}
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
            {t("sidebarPanel.searchResultCount", { count: results.length })}{truncated ? t("sidebarPanel.searchTruncated") : ""}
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
                onClick={() => void copyLocation(result)}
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
                    void copyLocation(result);
                  }
                }}
              >
                <div className="text-xs text-content-4">:{result.line}</div>
                <div className="mt-0.5 truncate font-mono text-sm text-content-2">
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

import { useState, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import type { ReactNode } from "react";
import { tauriGlobalSearch, tauriGetProjectPath } from "../../lib/tauri";
import { Icon } from "../common/Icons";
import { debounce } from "../../lib/utils";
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

export function SearchPanel() {
  const { t } = useTranslation();
  const MAX_RESULTS = 500;
  const [query, setQuery] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [regexMode, setRegexMode] = useState(false);
  const [results, setResults] = useState<SearchResult[]>([]);
  const [loading, setLoading] = useState(false);
  const rootPathRef = useRef("");

  const visibleResults = results.slice(0, MAX_RESULTS);
  const truncated = results.length > MAX_RESULTS;

  useEffect(() => {
    tauriGetProjectPath().then((p) => {
      rootPathRef.current = p;
    });
  }, []);

  const doSearch = debounce(async (q: string) => {
    if (!q.trim() || !rootPathRef.current) {
      setResults([]);
      return;
    }
    setLoading(true);
    try {
      const res = await tauriGlobalSearch(rootPathRef.current, q, caseSensitive, regexMode);
      setResults(res);
    } catch {
      setResults([]);
    } finally {
      setLoading(false);
    }
  }, 300);

  useEffect(() => {
    doSearch(query);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- doSearch 为 debounce 包装，故意不列入依赖
  }, [query, caseSensitive, regexMode]);

  return (
    <div className="flex flex-col h-full">
      <div className="p-2 border-b border-border shrink-0 space-y-2">
        <div className="flex items-center gap-1">
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t("search.placeholder")}
            className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary"
          />
          {loading && <Icon name="loading" size={16} className="animate-spin text-muted" />}
        </div>
        <div className="flex items-center gap-2 text-xs">
          <button
            onClick={() => setCaseSensitive(!caseSensitive)}
            className={`px-2 py-0.5 rounded ${caseSensitive ? "bg-surface-3 text-content" : "text-muted"}`}
          >
            Aa
          </button>
          <button
            onClick={() => setRegexMode(!regexMode)}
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
        {visibleResults.map((result, i) => (
          <div
            key={i}
            className="px-3 py-2 hover:bg-surface-2 cursor-pointer border-b border-border/50"
          >
            <div className="text-xs text-muted truncate">{result.path}:{result.line}</div>
            <div className="text-sm text-content-2 font-mono truncate mt-0.5">{highlightMatch(result.context.trim(), query, caseSensitive)}</div>
          </div>
        ))}
        {results.length === 0 && query && (
          <p className="text-xs text-muted text-center mt-4">{t("search.noResults")}</p>
        )}
      </div>
    </div>
  );
}

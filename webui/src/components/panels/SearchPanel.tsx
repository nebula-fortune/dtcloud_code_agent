import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { searchProjectFiles } from "../../lib/sidebarApi";

export function SearchPanel({ onInsertContext }: { onInsertContext?: (path: string) => void }) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<string[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState(false);

  useEffect(() => {
    const value = query.trim();
    if (!value) { setResults([]); setLoading(false); setError(false); return; }
    const controller = new AbortController();
    const timer = window.setTimeout(async () => {
      setLoading(true);
      setError(false);
      try {
        setResults(await searchProjectFiles(value, controller.signal));
      } catch (requestError) {
        if ((requestError as Error).name !== "AbortError") setError(true);
      } finally {
        if (!controller.signal.aborted) setLoading(false);
      }
    }, 300);
    return () => { window.clearTimeout(timer); controller.abort(); };
  }, [query]);

  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">{t("panel.search")}</h3>
      <input
        value={query}
        onChange={(event) => setQuery(event.target.value)}
        placeholder={t("sidebarPanel.searchPlaceholder")}
        aria-label={t("sidebarPanel.searchLabel")}
        className="w-full px-3 py-1.5 bg-base border border-border-1 rounded text-sm text-content outline-none focus:border-brand transition-colors"
      />
      {loading && <div className="mt-3 text-xs text-content-4">{t("sidebarPanel.searching")}</div>}
      {!loading && error && <div className="mt-3 text-xs text-danger" role="alert">{t("sidebarPanel.searchFailed")}</div>}
      {!loading && !error && query && results.length === 0 && <div className="mt-3 text-xs text-content-4">{t("sidebarPanel.noResults")}</div>}
      {results.length > 0 && <div className="mt-3 space-y-1">{results.map((result) => (
        <button key={result} type="button" className="block w-full truncate text-left text-xs text-content-3 hover:text-content" title={t("sidebarPanel.addResult", { path: result })} onClick={() => onInsertContext?.(result)}>{result}</button>
      ))}</div>}
    </div>
  );
}

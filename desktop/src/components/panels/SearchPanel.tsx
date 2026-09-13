import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { SearchPanel as SharedSearchPanel, type SearchTransport } from "@dtcloud/shared-ui/components/search/SearchPanel";
import { tauriGetProjectPath, tauriGlobalSearch } from "../../lib/tauri";
import { joinPath } from "../../lib/path";
import { LoadingSkeleton } from "../common/LoadingSkeleton";
import type { SearchResult } from "../../types";

const MAX_RESULTS = 500;

interface SearchPanelProps {
  onFileOpen?: (path: string, line: number, column: number) => void;
}

/**
 * 行级内容搜索薄壳：交互与渲染在 shared-ui SearchPanel，这里负责
 * Tauri transport（global_search 命令）、项目根路径门禁与点击结果跳编辑器。
 */
export function SearchPanel({ onFileOpen }: SearchPanelProps) {
  const { t } = useTranslation();
  // rootPath 用 state：就绪后才挂共享面板，避免"rootPath 拿到前输入永远无结果"
  const [rootPath, setRootPath] = useState<string | null>(null);
  // rootPath 拉取失败时面板功能整体不可用，必须显式提示而不是静默空结果
  const [rootFailed, setRootFailed] = useState(false);

  useEffect(() => {
    tauriGetProjectPath()
      .then((path) => (path ? setRootPath(path) : setRootFailed(true)))
      .catch(() => setRootFailed(true));
  }, []);

  const transport = useMemo<SearchTransport | null>(() => {
    if (!rootPath) return null;
    return {
      // Tauri invoke 本身不可取消，用 signal 包一层：防抖abort时以 AbortError
      // 拒绝，共享面板据此跳过错误展示且不回写过期结果（对齐旧 reqSeq 语义）。
      search: (query, options, signal) =>
        new Promise<SearchResult[]>((resolve, reject) => {
          const abortError = () => new DOMException("Aborted", "AbortError");
          if (signal?.aborted) {
            reject(abortError());
            return;
          }
          const onAbort = () => reject(abortError());
          signal?.addEventListener("abort", onAbort);
          tauriGlobalSearch(rootPath, query, options.caseSensitive ?? false, options.regexMode ?? false)
            .then(resolve, reject)
            .finally(() => signal?.removeEventListener("abort", onAbort));
        }),
    };
  }, [rootPath]);

  if (rootFailed) {
    return (
      <div className="p-3">
        <p className="text-xs text-danger" role="alert">{t("search.rootFailed")}</p>
      </div>
    );
  }
  if (!rootPath || !transport) {
    return <LoadingSkeleton />;
  }

  return (
    <div className="h-full overflow-y-auto">
      <SharedSearchPanel
        transport={transport}
        limit={MAX_RESULTS}
        showClearButton
        onOpenResult={onFileOpen
          ? (result) => onFileOpen(joinPath(rootPath, result.file), result.line, result.column)
          : undefined}
      />
    </div>
  );
}

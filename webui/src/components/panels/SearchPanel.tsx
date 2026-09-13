import { SearchPanel as SharedSearchPanel, type SearchTransport } from "@dtcloud/shared-ui/components/search/SearchPanel";
import { searchProjectContent } from "../../lib/panelApi";

// HTTP transport：/api/search 行级端点适配（实现在 panelApi，与 desktop 的 Tauri 命令对应）。
const httpSearchTransport: SearchTransport = { search: searchProjectContent };

interface SearchPanelProps {
  onInsertContext?: (path: string) => void;
}

/** 行级内容搜索：实现在 shared-ui SearchPanel，本壳仅注入 HTTP transport 与 200 条上限。 */
export function SearchPanel({ onInsertContext }: SearchPanelProps) {
  return <SharedSearchPanel transport={httpSearchTransport} limit={200} onInsertContext={onInsertContext} />;
}

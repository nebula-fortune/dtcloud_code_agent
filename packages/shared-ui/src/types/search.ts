// 行级内容搜索结果契约：desktop 由 src-tauri global_search 命令返回，
// webui 由 /api/search 端点返回，字段（snake_case）两端一致。
export interface SearchResult {
  file: string;
  line: number;
  column: number;
  text: string;
  before: string;
  after: string;
}

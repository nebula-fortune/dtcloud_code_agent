import type { SearchResult } from "../types/search";

export interface SearchResultGroup {
  file: string;
  items: Array<{ result: SearchResult; index: number }>;
}

/** 行级搜索结果按文件分组展示。
 *  items[].index 保留分组前的扁平全局索引，键盘 roving 导航与焦点管理不受分组影响。 */
export function groupSearchResults(results: readonly SearchResult[]): SearchResultGroup[] {
  const groups: SearchResultGroup[] = [];
  const byFile = new Map<string, SearchResultGroup>();
  results.forEach((result, index) => {
    let group = byFile.get(result.file);
    if (!group) {
      group = { file: result.file, items: [] };
      byFile.set(result.file, group);
      groups.push(group);
    }
    group.items.push({ result, index });
  });
  return groups;
}

export interface MatchSegment {
  text: string;
  /** true = 命中片段，调用方用 <mark> 高亮 */
  match: boolean;
}

export interface MatchSegmentOptions {
  caseSensitive?: boolean;
  /** true 时 query 按正则源码构造（与搜索后端语义一致），非法正则回退整段不高亮 */
  regexMode?: boolean;
}

/** 把文本按命中片段切开供 <mark> 渲染。
 *  字面量模式转义全部正则元字符；正则模式直接使用 query，
 *  修复"后端正则命中但前端按字面量高亮找不到"的不一致。 */
export function matchSegments(
  text: string,
  query: string,
  options: MatchSegmentOptions = {},
): MatchSegment[] {
  const { caseSensitive = false, regexMode = false } = options;
  if (!query.trim()) return [{ text, match: false }];
  const flags = caseSensitive ? "g" : "gi";
  let regex: RegExp;
  try {
    const source = regexMode ? query : query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    regex = new RegExp(`(${source})`, flags);
  } catch {
    return [{ text, match: false }];
  }
  const segments: MatchSegment[] = [];
  let last = 0;
  for (const match of text.matchAll(regex)) {
    if (match.index > last) segments.push({ text: text.slice(last, match.index), match: false });
    segments.push({ text: match[0], match: true });
    last = match.index + match[0].length;
  }
  if (last < text.length) segments.push({ text: text.slice(last), match: false });
  return segments.length > 0 ? segments : [{ text, match: false }];
}

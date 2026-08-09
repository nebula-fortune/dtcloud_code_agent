export interface ActiveFileReference {
  marker: "@" | "#";
  anchor: number;
  cursor: number;
  query: string;
}

const RECENT_KEY = "dtcloud.recent-context-files";
const MAX_RECENT = 8;

/** 识别光标所在的文件引用，引用必须位于行首或空白之后。 */
export function activeFileReference(text: string, cursor: number): ActiveFileReference | null {
  const prefix = text.slice(0, cursor);
  const match = prefix.match(/(?:^|\s)([@#])([^\s{}]*)$/);
  if (!match || match.index === undefined) return null;
  const marker = match[1];
  if (marker !== "@" && marker !== "#") return null;
  const markerOffset = match[0].lastIndexOf(marker);
  const anchor = match.index + markerOffset;
  return {
    marker,
    anchor,
    cursor,
    query: match[2] ?? "",
  };
}

/** 用规范引用替换当前输入片段；含空格路径使用花括号。 */
export function insertFileReference(
  text: string,
  active: ActiveFileReference,
  path: string,
): { text: string; cursor: number } {
  const normalized = path.replace(/\\/g, "/").replace(/^\.\//, "");
  const token = normalized.includes(" ")
    ? `${active.marker}{${normalized}} `
    : `${active.marker}${normalized} `;
  const next = text.slice(0, active.anchor) + token + text.slice(active.cursor);
  return { text: next, cursor: active.anchor + token.length };
}

/** 从输入中提取已引用路径，用于多文件状态展示。 */
export function fileReferencesIn(text: string): string[] {
  const refs: string[] = [];
  const seen = new Set<string>();
  const matcher = /(?:^|\s)[@#](?:\{([^}]+)\}|([^\s]+))/g;
  for (const match of text.matchAll(matcher)) {
    const path = match[1] ?? match[2];
    if (path && !seen.has(path)) {
      seen.add(path);
      refs.push(path);
    }
  }
  return refs;
}

export function removeFileReference(text: string, path: string): string {
  return text.replace(/(^|\s)([@#])(?:\{([^}]+)\}|([^\s]+))/g, (token, boundary: string, _marker: string, braced?: string, plain?: string) => {
    return (braced ?? plain) === path ? boundary : token;
  }).replace(/[ \t]{2,}/g, " ");
}

/** 对文件路径做轻量模糊排序：连续命中优先，文件名命中优先。 */
export function rankFilePaths(paths: string[], query: string, limit = 20): string[] {
  const q = query.trim().toLowerCase();
  if (!q) return paths.slice(0, limit);
  const score = (path: string): number | null => {
    const value = path.toLowerCase();
    const direct = value.indexOf(q);
    if (direct >= 0) {
      const basename = value.slice(value.lastIndexOf("/") + 1);
      return direct + (basename.includes(q) ? 0 : 100);
    }
    let cursor = 0;
    let gaps = 0;
    for (const char of q) {
      const found = value.indexOf(char, cursor);
      if (found < 0) return null;
      gaps += found - cursor;
      cursor = found + 1;
    }
    return 200 + gaps;
  };
  return paths
    .map((path) => ({ path, score: score(path) }))
    .filter((item): item is { path: string; score: number } => item.score !== null)
    .sort((a, b) => a.score - b.score || a.path.length - b.path.length || a.path.localeCompare(b.path))
    .slice(0, limit)
    .map((item) => item.path);
}

export function loadRecentFileReferences(storage: Storage = localStorage): string[] {
  try {
    const value = JSON.parse(storage.getItem(RECENT_KEY) ?? "[]");
    return Array.isArray(value) ? value.filter((item): item is string => typeof item === "string").slice(0, MAX_RECENT) : [];
  } catch {
    return [];
  }
}

export function rememberFileReference(path: string, storage: Storage = localStorage): string[] {
  const next = [path, ...loadRecentFileReferences(storage).filter((item) => item !== path)].slice(0, MAX_RECENT);
  try {
    storage.setItem(RECENT_KEY, JSON.stringify(next));
  } catch {
    // 存储不可用时仍返回当前内存结果。
  }
  return next;
}

/** 跨平台处理来自 Tauri 的本地路径，保留 Windows 的分隔符风格。 */
export function pathBasename(path: string): string {
  const normalized = path.replace(/[\\/]+$/, "") || path;
  return normalized.split(/[\\/]/).pop() || normalized;
}

export function pathDirname(path: string): string {
  const normalized = path.replace(/[\\/]+$/, "") || path;
  const separator = Math.max(normalized.lastIndexOf("/"), normalized.lastIndexOf("\\"));
  if (separator < 0) return "";
  if (separator === 0) return normalized.slice(0, 1);
  if (separator === 2 && /^[A-Za-z]:[\\/]$/.test(normalized.slice(0, 3))) {
    return normalized.slice(0, 3);
  }
  return normalized.slice(0, separator);
}

export function joinPath(parent: string, child: string): string {
  if (!parent) return child;
  const separator = parent.includes("\\") && !parent.includes("/") ? "\\" : "/";
  return `${parent.replace(/[\\/]+$/, "")}${separator}${child}`;
}

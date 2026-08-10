export function projectNameFromPath(path: string): string {
  const normalized = path.replace(/[\\/]+$/, "") || path;
  return normalized.split(/[\\/]/).pop() || normalized;
}

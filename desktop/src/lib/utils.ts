export function getFileIcon(name: string, isDir: boolean): string {
  if (isDir) return "📁";
  const ext = name.split(".").pop()?.toLowerCase();
  const icons: Record<string, string> = {
    py: "🐍", rs: "🦀", ts: "📘", tsx: "📘", js: "📙", jsx: "📙",
    json: "📋", css: "🎨", html: "🌐", vue: "💚", md: "📝", toml: "⚙️",
    xml: "📄", csv: "📊", sql: "🗄️", sh: "💥", yml: " YAML", yaml: " YAML",
  };
  return icons[ext || ""] || "📄";
}

export function getLanguage(path: string): string {
  const ext = path.split(".").pop()?.toLowerCase();
  const langs: Record<string, string> = {
    py: "python", rs: "rust", ts: "typescript", tsx: "typescript",
    js: "javascript", jsx: "javascript", json: "json", css: "css",
    html: "html", vue: "html", md: "markdown", xml: "xml", sh: "shell",
    toml: "ini", yml: "yaml", yaml: "yaml", sql: "sql",
  };
  return langs[ext || ""] || "plaintext";
}

export function formatTime(seconds: number): string {
  const m = Math.floor(seconds / 60);
  const s = seconds % 60;
  return `${m.toString().padStart(2, "0")}:${s.toString().padStart(2, "0")}`;
}

export function truncate(text: string, maxLen: number): string {
  if (text.length <= maxLen) return text;
  return text.slice(0, maxLen) + "...";
}

export function debounce<T extends (...args: any[]) => void>(fn: T, delay: number): (...args: Parameters<T>) => void {
  let timer: ReturnType<typeof setTimeout> | null = null;
  return (...args: Parameters<T>) => {
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => fn(...args), delay);
  };
}

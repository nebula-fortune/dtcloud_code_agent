/// 公共工具函数（消除组件间重复代码）。

/**
 * Markdown → HTML 渲染（轻量级，不依赖外部库）。
 */
export function renderMarkdown(text: string): string {
  if (!text) return "";
  let html = text;
  html = html.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  html = html.replace(/```(\w*)\n?([\s\S]*?)```/g, (_, _lang, code) =>
    `<pre><code>${code.trimEnd()}</code></pre>`);
  html = html.replace(/`([^`]+)`/g, "<code>$1</code>");
  html = html.replace(/^#### (.+)$/gm, "<h4>$1</h4>");
  html = html.replace(/^### (.+)$/gm, "<h3>$1</h3>");
  html = html.replace(/^## (.+)$/gm, "<h2>$1</h2>");
  html = html.replace(/^# (.+)$/gm, "<h1>$1</h1>");
  html = html.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
  html = html.replace(/(?<!\*)\*([^*\n]+)\*(?!\*)/g, "<em>$1</em>");
  html = html.replace(/\[([^\]]+)\]\(([^)]+)\)/g, '<a href="$2" target="_blank">$1</a>');
  html = html.replace(/^[-*] (.+)$/gm, "<li>$1</li>");
  html = html.replace(/(<li>.*?<\/li>\n?)+/g, "<ul>$&</ul>");
  html = html.replace(/^\d+\. (.+)$/gm, "<li>$1</li>");
  html = html.replace(/^---+\s*$/gm, "<hr>");
  html = html.replace(/\n\n/g, "</p><p>");
  return `<p>${html}</p>`;
}

/**
 * 文件扩展名 → 图标映射。
 */
const FILE_ICONS: Record<string, string> = {
  py: "🐍", rs: "🦀", js: "📜", ts: "📜", vue: "💚",
  html: "🌐", css: "🎨", json: "📋", md: "📝", xml: "📄",
  toml: "⚙️", yaml: "⚙️", yml: "⚙️", sh: "💻", go: "🐹",
  java: "☕", c: "📘", cpp: "📘", h: "📘", sql: "🗄️",
};

export function getFileIcon(name: string, isDir: boolean = false): string {
  if (isDir) return "📁";
  const ext = name.split(".").pop()?.toLowerCase();
  return FILE_ICONS[ext || ""] || "📄";
}

/**
 * 工具名称 → 图标映射。
 */
const TOOL_ICONS: Record<string, string> = {
  bash: "💻", read_file: "📖", write_file: "📝", edit_file: "✏️",
  grep: "🔍", glob: "📂", list_directory: "📁", search_replace: "🔄",
  web_search: "🌐", web_fetch: "🌐", ask_user: "❓", todowrite: "📋",
  code_review: "🔍", open_file: "📂", move_file: "📦", read_image: "🖼️",
  list_symbols: "🔣", read_symbol: "🔣", find_references: "🔗",
  trace_callers: "📞", trace_callees: "📞", trace_chain: "🔗",
  blast_radius: "💥", file_dependencies: "📊", use_skill: "⚡",
  plan_exit: "📋", auto_fix: "🔧", change_dir: "📁",
  remember: "🧠", recall: "🧠", forget: "🧠",
};

export function getToolIcon(name: string): string {
  return TOOL_ICONS[name] || "⚙️";
}

/**
 * 语言检测（文件路径 → Monaco 语言 ID）。
 */
export function getLanguage(path: string): string {
  const ext = path.split(".").pop()?.toLowerCase();
  const map: Record<string, string> = {
    rs: "rust", py: "python", js: "javascript", ts: "typescript",
    vue: "html", html: "html", css: "css", json: "json",
    md: "markdown", toml: "ini", xml: "xml", yaml: "yaml",
    yml: "yaml", sh: "shell", go: "go", java: "java",
    c: "c", cpp: "cpp", sql: "sql",
  };
  return map[ext || ""] || "plaintext";
}

/**
 * 格式化时间（秒 → MM:SS）。
 */
export function formatTime(seconds: number): string {
  const m = Math.floor(seconds / 60);
  const s = seconds % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

/**
 * 截断字符串（避免过长显示）。
 */
export function truncate(text: string, maxLen: number = 100): string {
  if (text.length <= maxLen) return text;
  return text.slice(0, maxLen) + "...";
}

/**
 * 防抖函数。
 */
export function debounce<T extends (...args: any[]) => void>(
  fn: T,
  delay: number
): (...args: Parameters<T>) => void {
  let timer: number | null = null;
  return (...args: Parameters<T>) => {
    if (timer) clearTimeout(timer);
    timer = window.setTimeout(() => fn(...args), delay);
  };
}

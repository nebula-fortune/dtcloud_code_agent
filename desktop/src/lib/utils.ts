/**
 * 将任意错误（Error / Tauri 字符串 / 未知对象）归一化为用户可读文案。
 *
 * Tauri 后端抛出的错误通常是字符串（Rust 端 `Err(String)`）或 `{ message }` 对象。
 * 这里统一处理，避免各面板各自拼接 `${e}` 把原始异常对象渲染到 UI。
 *
 * @param e 任意 catch 到的值
 * @param fallback 没有可读信息时的兜底文案（必填——调用方传 t("error.operationFailed")
 *   等本地化文案；本层是纯函数无法访问 i18n，不提供英文硬编码默认值）
 */
import type { IconName } from "@dtcloud/shared-ui/components/Icons";
// Tauri 运行时不可用时（纯浏览器、开发调试）的友好兜底文案。
// 中英双语并列，因为此层无法访问 i18n（formatError 是纯函数，被 lib 早期加载）。
const RUNTIME_UNAVAILABLE_TEXT =
  "桌面运行时不可用，请在 DTCloud Code 桌面应用中打开此页面 / Desktop runtime unavailable — open in the DTCloud Code desktop app";

export function formatError(e: unknown, fallback: string): string {
  // 优先识别 Tauri 运行时缺失（code 标记），给出统一友好提示而非裸露内部错误
  if (e && typeof e === "object" && (e as { code?: unknown }).code === "RUNTIME_UNAVAILABLE") {
    return RUNTIME_UNAVAILABLE_TEXT;
  }
  if (typeof e === "string") return e || fallback;
  if (e instanceof Error) return e.message || fallback;
  if (e && typeof e === "object") {
    const msg = (e as { message?: unknown }).message;
    if (typeof msg === "string" && msg) return msg;
    // 兜底：直接 String 化（可能是 Rust enum 的字符串）
    const str = String(e);
    if (str && str !== "[object Object]") return str;
  }
  return fallback;
}

/**
 * Rust 端命令错误码的结构化解析结果。
 *
 * 后端约定：错误码形如 `SPEC_NO_API_KEY`（纯码）或 `SPEC_API_ERROR|404|not found`
 * （码 + `|` 分隔的动态字段）。前端用此函数把错误码转成 i18n key + 插值参数，
 * 再由调用点的 `t()` 翻译，避免 Rust 端硬编码中文/英文错误。
 */
export interface ParsedCommandError {
  /** i18n key，如 `spec.errors.SPEC_NO_API_KEY` */
  i18nKey: string;
  /** i18n 插值参数，如 `{ status: "404", detail: "not found" }` */
  params?: Record<string, string>;
}

/**
 * 把 SPEC_* 错误码解析成 `{ i18nKey, params }`。
 *
 * @param raw catch 到的错误（通常是字符串，Tauri 后端 `Err(String)`）
 * @param i18nNamespace 错误码所在 i18n 命名空间，如 `spec.errors`
 * @returns 命中错误码则返回结构化结果；否则返回 null（调用方走 formatError 兜底）
 */
export function parseCommandError(
  raw: unknown,
  i18nNamespace: string,
): ParsedCommandError | null {
  const code = typeof raw === "string" ? raw : (raw as { message?: unknown })?.message;
  if (typeof code !== "string" || !code) return null;

  // 码 | 字段1 | 字段2 ...（字段数量由具体错误码约定）
  const parts = code.split("|");
  const errCode = parts[0]?.trim();
  if (!errCode || !/^[A-Z][A-Z0-9_]*$/.test(errCode)) return null;

  const i18nKey = `${i18nNamespace}.${errCode}`;

  // SPEC_API_ERROR|<status>|<detail> → { status, detail }
  // SPEC_NETWORK|<message> → { error }
  if (errCode.endsWith("_API_ERROR") && parts.length >= 3) {
    return { i18nKey, params: { status: parts[1] ?? "", detail: parts.slice(2).join("|") } };
  }
  if (errCode === "SPEC_NETWORK" && parts.length >= 2) {
    return { i18nKey, params: { error: parts.slice(1).join("|") } };
  }
  return { i18nKey };
}

/**
 * 文件树图标：返回共享 Icons 的 IconName，由调用方用 <Icon> 渲染。
 * 之前返回 emoji（📁🐍🦀…），各平台渲染不一致且无法继承颜色/尺寸。
 */
export function getFileIcon(name: string, isDir: boolean): IconName {
  if (isDir) return "folder";
  const ext = name.split(".").pop()?.toLowerCase();
  const codeExts = ["py", "rs", "ts", "tsx", "js", "jsx", "css", "html", "vue", "sh", "sql"];
  const textExts = ["md", "json", "toml", "xml", "csv", "yml", "yaml"];
  if (ext && codeExts.includes(ext)) return "fileCode";
  if (ext && textExts.includes(ext)) return "fileText";
  return "file";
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

export function debounce<T extends (...args: never[]) => void>(fn: T, delay: number): (...args: Parameters<T>) => void {
  let timer: ReturnType<typeof setTimeout> | null = null;
  return (...args: Parameters<T>) => {
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => fn(...args), delay);
  };
}

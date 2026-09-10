/** 把 unknown 错误规整为可展示文本：Error.message → 对象 message → String 化，
 *  都为空时回退 fallback。端特有识别（如 Tauri 运行时缺失）留在端内包装。 */
export function errorMessage(e: unknown, fallback: string): string {
  if (typeof e === "string") return e || fallback;
  if (e instanceof Error) return e.message || fallback;
  if (e && typeof e === "object") {
    const msg = (e as { message?: unknown }).message;
    if (typeof msg === "string" && msg) return msg;
    const str = String(e);
    if (str && str !== "[object Object]") return str;
  }
  return fallback;
}

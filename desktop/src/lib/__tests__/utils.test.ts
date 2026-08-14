import { describe, it, expect } from "vitest";
import { getFileIcon, getLanguage, formatTime, truncate, formatError, parseCommandError } from "../utils";

describe("utils", () => {
  describe("getFileIcon", () => {
    it("目录返回文件夹图标", () => {
      expect(getFileIcon("any", true)).toBe("folder");
    });

    it("代码扩展名返回 fileCode 图标", () => {
      expect(getFileIcon("main.py", false)).toBe("fileCode");
      expect(getFileIcon("main.rs", false)).toBe("fileCode");
      expect(getFileIcon("app.tsx", false)).toBe("fileCode");
    });

    it("文档/配置扩展名返回 fileText 图标", () => {
      expect(getFileIcon("readme.md", false)).toBe("fileText");
      expect(getFileIcon("package.json", false)).toBe("fileText");
      expect(getFileIcon("cargo.toml", false)).toBe("fileText");
    });

    it("未知扩展名返回默认文件图标", () => {
      expect(getFileIcon("file.unknownext", false)).toBe("file");
    });
  });

  describe("getLanguage", () => {
    it("映射已知扩展名", () => {
      expect(getLanguage("a.py")).toBe("python");
      expect(getLanguage("b.rs")).toBe("rust");
      expect(getLanguage("c.xml")).toBe("xml");
    });

    it("未知扩展名回退为 plaintext", () => {
      expect(getLanguage("a.xyz")).toBe("plaintext");
    });
  });

  describe("formatTime", () => {
    it("格式化分秒并补零", () => {
      expect(formatTime(0)).toBe("00:00");
      expect(formatTime(65)).toBe("01:05");
      expect(formatTime(600)).toBe("10:00");
    });
  });

  describe("truncate", () => {
    it("短文本原样返回", () => {
      expect(truncate("abc", 10)).toBe("abc");
    });

    it("超长文本截断并加省略号", () => {
      expect(truncate("abcdefghij", 5)).toBe("abcde...");
    });
  });

  describe("formatError", () => {
    it("字符串错误直接返回", () => {
      expect(formatError("网络错误")).toBe("网络错误");
    });

    it("空字符串走兜底", () => {
      expect(formatError("", "默认")).toBe("默认");
    });

    it("Error 对象取 message", () => {
      expect(formatError(new Error("boom"))).toBe("boom");
    });

    it("带 message 的对象取 message", () => {
      expect(formatError({ message: "tauri error" })).toBe("tauri error");
    });

    it("普通对象用 String 兜底", () => {
      // {a:1} 的 String 是 "[object Object]"，应走 fallback
      expect(formatError({ a: 1 }, "失败")).toBe("失败");
    });

    it("null/undefined 走 fallback", () => {
      expect(formatError(null, "默认")).toBe("默认");
      expect(formatError(undefined, "默认")).toBe("默认");
    });

    it("不传 fallback 默认为 Operation failed", () => {
      expect(formatError(null)).toBe("Operation failed");
    });

    it("RUNTIME_UNAVAILABLE code 返回友好兜底文案", () => {
      // 模拟 tauri.ts 在无 Tauri 壳时抛出的带 code 标记错误
      const err: Error & { code?: string } = new Error("Tauri runtime unavailable");
      err.code = "RUNTIME_UNAVAILABLE";
      const result = formatError(err);
      // 应返回中英双语友好提示，而非裸露的英文 message
      expect(result).toContain("桌面运行时不可用");
      expect(result).toContain("Desktop runtime unavailable");
    });
  });

  describe("parseCommandError", () => {
    const NS = "spec.errors";

    it("纯错误码 → i18nKey 无参数", () => {
      expect(parseCommandError("SPEC_NO_API_KEY", NS)).toEqual({
        i18nKey: "spec.errors.SPEC_NO_API_KEY",
      });
    });

    it("SPEC_API_ERROR|status|detail → 带参数", () => {
      const r = parseCommandError("SPEC_API_ERROR|404|not found", NS);
      expect(r).toEqual({
        i18nKey: "spec.errors.SPEC_API_ERROR",
        params: { status: "404", detail: "not found" },
      });
    });

    it("SPEC_API_ERROR detail 含 | 时合并", () => {
      const r = parseCommandError("SPEC_API_ERROR|500|err|pipe|here", NS);
      expect(r?.params?.detail).toBe("err|pipe|here");
    });

    it("SPEC_NETWORK|message → { error }", () => {
      expect(parseCommandError("SPEC_NETWORK|timeout", NS)).toEqual({
        i18nKey: "spec.errors.SPEC_NETWORK",
        params: { error: "timeout" },
      });
    });

    it("非错误码字符串 → null（走 formatError 兜底）", () => {
      expect(parseCommandError("网络错误", NS)).toBeNull();
      expect(parseCommandError("just some text", NS)).toBeNull();
    });

    it("空值 → null", () => {
      expect(parseCommandError(null, NS)).toBeNull();
      expect(parseCommandError(undefined, NS)).toBeNull();
      expect(parseCommandError("", NS)).toBeNull();
    });

    it("小写 / 含特殊字符 → null（必须是全大写下划线码）", () => {
      expect(parseCommandError("lower_case", NS)).toBeNull();
      expect(parseCommandError("SPEC-no-dash", NS)).toBeNull();
    });
  });
});

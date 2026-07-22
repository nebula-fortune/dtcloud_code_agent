import { describe, it, expect } from "vitest";
import { getFileIcon, getLanguage, formatTime, truncate } from "../utils";

describe("utils", () => {
  describe("getFileIcon", () => {
    it("目录返回文件夹图标", () => {
      expect(getFileIcon("any", true)).toBe("📁");
    });

    it("按扩展名返回对应图标", () => {
      expect(getFileIcon("main.py", false)).toBe("🐍");
      expect(getFileIcon("main.rs", false)).toBe("🦀");
      expect(getFileIcon("readme.md", false)).toBe("📝");
    });

    it("未知扩展名返回默认文件图标", () => {
      expect(getFileIcon("file.unknownext", false)).toBe("📄");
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
});

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

// 交互可见性/目标尺寸是纯 CSS 行为（:focus-within、@media (hover: none)），
// jsdom 无法计算伪类与媒体查询，这里直接断言样式表中的关键规则不回归。
// 注意：不能用 `import ... from "./chat.css?raw"`（vitest 默认把 CSS 模块
// 替换为空导出），也不能用 `new URL("./chat.css", import.meta.url)`（vite
// 会把它改写成 asset 引用），因此从包根 cwd 直接读文件。
const chatCss = readFileSync(join(process.cwd(), "src/styles/chat.css"), "utf8");
describe("chat.css accessibility rules", () => {
  it("shows message actions on hover and focus-within", () => {
    expect(chatCss).toMatch(/\.msg-bubble:hover \.msg-actions,\s*\.msg-actions:focus-within\s*\{\s*opacity:\s*1/);
  });

  it("shows the code-copy button on wrap focus-within", () => {
    expect(chatCss).toContain(".md-code-wrap:focus-within .md-code-copy");
  });

  it("keeps actions always visible on touch devices", () => {
    const hoverNone = chatCss.match(/@media \(hover: none\) \{([\s\S]*?)\n\}/)?.[1] ?? "";
    expect(hoverNone).toContain(".msg-actions");
    expect(hoverNone).toContain(".md-code-copy");
    expect(hoverNone).toMatch(/opacity:\s*1/);
  });

  it("enforces a 32px minimum hit area on message action buttons", () => {
    const rule = chatCss.match(/\.msg-action-btn \{([\s\S]*?)\}/)?.[1] ?? "";
    expect(rule).toContain("min-width: 32px");
    expect(rule).toContain("min-height: 32px");
  });

  it("enforces a 32px minimum hit area on the code copy button", () => {
    const rule = chatCss.match(/\.md-code-copy \{([\s\S]*?)\}/)?.[1] ?? "";
    expect(rule).toContain("min-width: 32px");
    expect(rule).toContain("min-height: 32px");
  });

  it("enforces a 32px hit area on queued-message remove buttons", () => {
    const rule = chatCss.match(/\.queued-message-remove \{([\s\S]*?)\}/)?.[1] ?? "";
    expect(rule).toContain("width: 32px");
    expect(rule).toContain("height: 32px");
  });
});

import { describe, it, expect } from "vitest";
import { renderMarkdown } from "../markdown";

describe("renderMarkdown", () => {
  it("渲染标题", () => {
    expect(renderMarkdown("# 标题")).toContain("<h1>");
  });

  it("代码块被转义，原始 HTML 不注入", () => {
    const html = renderMarkdown("```\n<script>alert(1)</script>\n```");
    expect(html).toContain("&lt;script&gt;");
    expect(html).not.toContain("<script>alert(1)</script>");
  });

  it("仅允许 http/https/mailto 链接，剥离 javascript: 链接", () => {
    expect(renderMarkdown("[g](https://x.com)")).toContain('href="https://x.com"');
    const bad = renderMarkdown("[x](javascript:alert(1))");
    expect(bad).not.toContain("javascript:");
    expect(bad).toContain("x");
  });

  it("无序列表渲染为 ul/li", () => {
    const html = renderMarkdown("- a\n- b");
    expect(html).toContain("<ul>");
    expect(html).toContain("<li>a</li>");
  });

  it("支持嵌套列表和 GFM 表格", () => {
    const html = renderMarkdown("- parent\n  - **child**\n\n| A | B |\n| - | - |\n| 1 | 2 |");
    expect(html).toContain("<strong>child</strong>");
    expect(html).toContain("<table>");
  });

  it("清除原始事件处理器和危险标签", () => {
    const html = renderMarkdown('<img src=x onerror="alert(1)"> [bad](javascript:alert(1))');
    expect(html).not.toContain("onerror");
    expect(html).not.toContain("javascript:");
    expect(html).not.toContain("<img");
  });
});

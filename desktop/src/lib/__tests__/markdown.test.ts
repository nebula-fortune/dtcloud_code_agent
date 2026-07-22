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
});

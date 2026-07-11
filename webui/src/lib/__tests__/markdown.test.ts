import { describe, it, expect } from "vitest";
import { renderMarkdown } from "../markdown";

describe("renderMarkdown", () => {
  it("escapes HTML", () => {
    expect(renderMarkdown("<script>alert(1)</script>")).not.toContain("<script>");
  });

  it("renders bold", () => {
    const html = renderMarkdown("**bold**");
    expect(html).toContain("<strong>bold</strong>");
  });

  it("renders italic", () => {
    const html = renderMarkdown("*italic*");
    expect(html).toContain("<em>italic</em>");
  });

  it("renders inline code", () => {
    const html = renderMarkdown("`code`");
    expect(html).toContain("<code>code</code>");
  });

  it("renders code block", () => {
    const html = renderMarkdown("```\nhello\n```");
    expect(html).toContain("<pre");
    expect(html).toContain("hello");
  });

  it("renders heading", () => {
    const html = renderMarkdown("## Title");
    expect(html).toContain("<h2>Title</h2>");
  });

  it("renders link", () => {
    const html = renderMarkdown("[text](http://example.com)");
    expect(html).toContain('<a href="http://example.com"');
    expect(html).toContain(">text</a>");
  });

  it("renders unordered list", () => {
    const html = renderMarkdown("- item1\n- item2");
    expect(html).toContain("<ul");
    expect(html).toContain("<li>item1</li>");
    expect(html).toContain("<li>item2</li>");
  });

  it("renders ordered list", () => {
    const html = renderMarkdown("1. first\n2. second");
    expect(html).toContain("<ol");
    expect(html).toContain("<li>first</li>");
  });

  it("renders blockquote", () => {
    const html = renderMarkdown("> quote");
    expect(html).toContain("<blockquote>quote</blockquote>");
  });
});

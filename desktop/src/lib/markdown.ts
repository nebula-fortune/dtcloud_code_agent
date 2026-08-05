import DOMPurify from "dompurify";

export function renderMarkdown(raw: string): string {
  const codeBlocks: string[] = [];

  // Extract code blocks first
  let text = raw.replace(/```(\w*)\n?([\s\S]*?)```/g, (_, _lang, code: string) => {
    const idx = codeBlocks.length;
    codeBlocks.push(
      `<pre class="md-pre"><code>${esc(code.trimEnd())}</code></pre>`
    );
    return `\x00CODE${idx}\x00`;
  });

  text = esc(text);

  // Headings
  text = text.replace(/^### (.+)$/gm, "<h3>$1</h3>");
  text = text.replace(/^## (.+)$/gm, "<h2>$1</h2>");
  text = text.replace(/^# (.+)$/gm, "<h1>$1</h1>");

  // Horizontal rule
  text = text.replace(/^---+\s*$/gm, "<hr>");

  // Blockquote
  text = text.replace(/^&gt; (.+)$/gm, "<blockquote>$1</blockquote>");

  // Bold and italic
  text = text.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
  text = text.replace(/(^|[^*])\*([^*\n]+)\*(?!\*)/g, "$1<em>$2</em>");

  // Inline code
  text = text.replace(/`([^`]+)`/g, "<code>$1</code>");

  // Links - Sanitize URLs, only allow http/https/mailto
  text = text.replace(
    /\[([^\]]+)\]\(([^)]+)\)/g,
    (match, label: string, url: string) => {
      const trimmedUrl = url.trim();
      if (/^(https?:|mailto:)/i.test(trimmedUrl)) {
        return `<a href="${trimmedUrl}" target="_blank" rel="noopener">${label}</a>`;
      }
      return label; // Strip dangerous URLs, keep label text
    }
  );

  // Unordered lists
  text = text.replace(/^[-*] (.+)$/gm, "<li>$1</li>");
  text = text.replace(/(?:<li>.*?<\/li>\n?)+/g, (m) => `<ul>${m}</ul>`);

  // Ordered lists
  text = text.replace(/^\d+\. (.+)$/gm, "<li>$1</li>");
  text = text.replace(/(?:<li>.*?<\/li>\n?)+(?!<\/ul>)/g, (m) =>
    m.includes("<ul") ? m : `<ol>${m}</ol>`
  );

  // Tables
  text = text.replace(
    /^\|(.+)\|\n\|[-:\s|]+\|\n((?:\|.+\|\n?)+)/gm,
    (_, header: string, rows: string) => {
      const hCells = header
        .split("|")
        .filter((c) => c.trim())
        .map((c) => `<th>${c.trim()}</th>`)
        .join("");
      const rCells = rows
        .trim()
        .split("\n")
        .map((r) => {
          const cells = r
            .split("|")
            .filter((c) => c.trim())
            .map((c) => `<td>${c.trim()}</td>`)
            .join("");
          return `<tr>${cells}</tr>`;
        })
        .join("");
      return `<table><thead><tr>${hCells}</tr></thead><tbody>${rCells}</tbody></table>`;
    }
  );

  // Paragraphs
  text = text
    .split(/\n\n+/)
    .map((block) => {
      const trimmed = block.trim();
      if (!trimmed) return "";
      if (/^<(h\d|ul|ol|li|pre|blockquote|hr|table)/.test(trimmed)) {
        return trimmed;
      }
      return `<p>${trimmed.replace(/\n/g, "<br>")}</p>`;
    })
    .join("\n");

  // Restore code blocks
  // eslint-disable-next-line no-control-regex -- NUL 字节作为占位符，用于保护代码块内容不被其它规则误改
  text = text.replace(/\x00CODE(\d+)\x00/g, (_, idx) => codeBlocks[+idx] || "");

  // 兜底净化：手写 esc 已做基本 XSS 防护，这里用 DOMPurify 兜底，
  // 防止未来新增 markdown 规则时漏掉某个分支导致注入。
  // 允许常规标签 + target/rel（链接新窗口打开）
  return DOMPurify.sanitize(text, {
    ALLOWED_TAGS: [
      "h1", "h2", "h3", "h4", "h5", "h6",
      "p", "br", "hr",
      "strong", "em", "del", "code", "pre",
      "blockquote",
      "ul", "ol", "li",
      "table", "thead", "tbody", "tr", "th", "td",
      "a", "span",
    ],
    ALLOWED_ATTR: ["href", "target", "rel", "class"],
  });
}

function esc(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

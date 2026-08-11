import i18n from "../i18n";

export function renderMarkdown(raw: string): string {
  const codeBlocks: string[] = [];

  // Extract code blocks first. Each block is wrapped in a container div
  // with a "Copy" button (rendered as a small <button> next to the
  // <pre>); the actual click handler is bound in MessageBubble.tsx via
  // event delegation so we don't pay React render cost per code block.
  let text = raw.replace(/```(\w*)\n?([\s\S]*?)```/g, (_, _lang, code: string) => {
    const idx = codeBlocks.length;
    const escaped = esc(code.trimEnd());
    // The `data-code` attribute carries the unescaped source so the
    // delegated click handler can copy the raw text without parsing
    // HTML back to text. Quoted safely — `esc()` is idempotent on the
    // attribute encoder side.
    codeBlocks.push(
      `<div class="md-code-wrap" data-code-block="${idx}">` +
        `<button class="md-code-copy" type="button" aria-label="${i18n.t("markdown.copyCode")}">${i18n.t("markdown.copy")}</button>` +
        `<pre class="md-pre" data-code="${escaped}"><code>${escaped}</code></pre>` +
        `</div>`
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

  return text;
}

function esc(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

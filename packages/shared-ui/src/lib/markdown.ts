import DOMPurify from "dompurify";
import { Marked, Renderer, type Tokens } from "marked";

export interface MarkdownRenderOptions {
  codeCopy?: {
    label: string;
    ariaLabel: string;
  };
}

const ALLOWED_TAGS = [
  "h1", "h2", "h3", "h4", "h5", "h6",
  "p", "br", "hr", "strong", "em", "del", "code", "pre",
  "blockquote", "ul", "ol", "li",
  "table", "thead", "tbody", "tr", "th", "td",
  "a", "span", "div", "button",
];

const ALLOWED_ATTR = [
  "href", "title", "target", "rel", "class", "type",
  "aria-label", "data-code", "data-code-block",
];

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function createRenderer(options: MarkdownRenderOptions): Renderer {
  const renderer = new Renderer();

  renderer.link = function ({ href, title, tokens }: Tokens.Link) {
    const label = this.parser.parseInline(tokens);
    const titleAttribute = title ? ` title="${escapeHtml(title)}"` : "";
    return `<a href="${escapeHtml(href)}" target="_blank" rel="noopener noreferrer"${titleAttribute}>${label}</a>`;
  };

  renderer.code = ({ text, lang }: Tokens.Code) => {
    const escaped = escapeHtml(text);
    const language = lang?.match(/^[\w-]+/)?.[0];
    const className = language ? ` class="language-${escapeHtml(language)}"` : "";
    const code = `<pre class="md-pre" data-code="${escaped}"><code${className}>${escaped}</code></pre>`;
    if (!options.codeCopy) return code;
    return (
      `<div class="md-code-wrap" data-code-block="true">` +
      `<button class="md-code-copy" type="button" aria-label="${escapeHtml(options.codeCopy.ariaLabel)}">` +
      `${escapeHtml(options.codeCopy.label)}</button>${code}</div>`
    );
  };

  return renderer;
}

export function renderMarkdown(raw: string, options: MarkdownRenderOptions = {}): string {
  const marked = new Marked({
    async: false,
    breaks: true,
    gfm: true,
    renderer: createRenderer(options),
  });
  const parsed = marked.parse(raw) as string;
  return DOMPurify.sanitize(parsed, {
    ALLOWED_TAGS,
    ALLOWED_ATTR,
    ALLOW_ARIA_ATTR: true,
    ALLOW_DATA_ATTR: true,
  });
}

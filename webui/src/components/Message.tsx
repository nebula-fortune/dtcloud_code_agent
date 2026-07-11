import type { Message } from '../api';

interface Props {
  message: Message;
}

export function MessageBubble({ message }: Props) {
  const isUser = message.role === 'user';
  const isTool = message.role === 'tool';

  if (isTool) {
    return (
      <div class="flex justify-start">
        <div class="bg-green-900/30 text-green-300 text-xs rounded-lg px-3 py-2 max-w-[80%] font-mono">
          {message.content}
        </div>
      </div>
    );
  }

  return (
    <div class={`flex ${isUser ? 'justify-end' : 'justify-start'}`}>
      <div
        class={`rounded-lg px-4 py-3 max-w-[80%] ${
          isUser
            ? 'bg-accent2 text-white'
            : 'bg-surface text-text'
        }`}
      >
        {isUser ? (
          <p class="whitespace-pre-wrap">{message.content}</p>
        ) : (
          <div
            class="prose prose-invert max-w-none assistant-content"
            dangerouslySetInnerHTML={{ __html: renderContent(message.content) }}
          />
        )}
      </div>
    </div>
  );
}

function renderContent(raw: string): string {
  // 1. 提取代码块（避免内部内容被处理）
  const codeBlocks: string[] = [];
  let text = raw.replace(/```(\w*)\n?([\s\S]*?)```/g, (_, lang, code) => {
    const idx = codeBlocks.length;
    codeBlocks.push(
      `<pre class="cb"><code>${esc(code.trimEnd())}</code></pre>`
    );
    return `\x00CODE${idx}\x00`;
  });

  // 2. 转义 HTML（防 XSS，同时清理 AI 误输出的 HTML 标签）
  text = esc(text);

  // 3. Markdown 语法处理
  // 标题
  text = text.replace(/^### (.+)$/gm, '<h3>$1</h3>');
  text = text.replace(/^## (.+)$/gm, '<h2>$1</h2>');
  text = text.replace(/^# (.+)$/gm, '<h1>$1</h1>');

  // 分割线
  text = text.replace(/^---+\s*$/gm, '<hr>');

  // 引用
  text = text.replace(/^&gt; (.+)$/gm, '<blockquote>$1</blockquote>');

  // 加粗 + 斜体
  text = text.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
  text = text.replace(/(^|[^*])\*([^*\n]+)\*(?!\*)/g, '$1<em>$2</em>');

  // 行内代码
  text = text.replace(/`([^`]+)`/g, '<code>$1</code>');

  // 链接
  text = text.replace(/\[([^\]]+)\]\(([^)]+)\)/g, '<a href="$2" target="_blank">$1</a>');

  // 无序列表
  text = text.replace(/^[-*] (.+)$/gm, '<li>$1</li>');
  text = text.replace(/(?:<li>.*?<\/li>\n?)+/g, (m) => `<ul>${m}</ul>`);

  // 有序列表
  text = text.replace(/^\d+\. (.+)$/gm, '<li>$1</li>');
  text = text.replace(/(?:<li>.*?<\/li>\n?)+(?!<\/ul>)/g, (m) =>
    m.includes('<ul') ? m : `<ol>${m}</ol>`
  );

  // 表格（简单支持）
  text = text.replace(/^\|(.+)\|\n\|[-:\s|]+\|\n((?:\|.+\|\n?)+)/gm, (_, header, rows) => {
    const hCells = header.split('|').filter((c: string) => c.trim()).map((c: string) => `<th>${c.trim()}</th>`).join('');
    const rCells = rows.trim().split('\n').map((r: string) => {
      const cells = r.split('|').filter((c: string) => c.trim()).map((c: string) => `<td>${c.trim()}</td>`).join('');
      return `<tr>${cells}</tr>`;
    }).join('');
    return `<table><thead><tr>${hCells}</tr></thead><tbody>${rCells}</tbody></table>`;
  });

  // 段落（把连续的非 HTML 行包裹 <p>）
  text = text.split(/\n\n+/).map(block => {
    const trimmed = block.trim();
    if (!trimmed) return '';
    if (/^<(h\d|ul|ol|li|pre|blockquote|hr|table)/.test(trimmed)) {
      return trimmed;
    }
    return `<p>${trimmed.replace(/\n/g, '<br>')}</p>`;
  }).join('\n');

  // 4. 还原代码块
  text = text.replace(/\x00CODE(\d+)\x00/g, (_, idx) => codeBlocks[+idx] || '');

  return text;
}

function esc(s: string): string {
  return s
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;');
}
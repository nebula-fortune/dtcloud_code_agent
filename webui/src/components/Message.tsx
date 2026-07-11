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
            class="prose prose-invert max-w-none"
            dangerouslySetInnerHTML={{ __html: renderContent(message.content) }}
          />
        )}
      </div>
    </div>
  );
}

function renderContent(text: string): string {
  let html = text;

  // Code blocks (must be processed before inline code)
  html = html.replace(/```(\w*)\n?([\s\S]*?)```/g, (_, _lang, code) =>
    `<pre class="bg-black/30 p-3 rounded-lg overflow-x-auto text-sm my-2"><code>${code.trimEnd()}</code></pre>`
  );

  // Inline code
  html = html.replace(/`([^`]+)`/g, '<code class="bg-black/30 px-1.5 py-0.5 rounded text-sm">$1</code>');

  // Headings
  html = html.replace(/^### (.+)$/gm, '<h3 class="text-white text-base font-bold mt-3 mb-1">$1</h3>');
  html = html.replace(/^## (.+)$/gm, '<h2 class="text-white text-lg font-bold mt-4 mb-2">$1</h2>');
  html = html.replace(/^# (.+)$/gm, '<h1 class="text-white text-xl font-bold mt-4 mb-2">$1</h1>');

  // Bold
  html = html.replace(/\*\*([^*]+)\*\*/g, '<strong class="text-white">$1</strong>');

  // Italic
  html = html.replace(/\*([^*\n]+)\*(?!\*)/g, '<em>$1</em>');

  // Links
  html = html.replace(/\[([^\]]+)\]\(([^)]+)\)/g, '<a href="$2" target="_blank" class="text-accent hover:underline">$1</a>');

  // Unordered lists
  html = html.replace(/^[-*] (.+)$/gm, '<li>$1</li>');
  html = html.replace(/(<li>.*?<\/li>\n?)+/g, '<ul class="list-disc pl-5 my-2 space-y-1">$&</ul>');

  // Ordered lists
  html = html.replace(/^\d+\. (.+)$/gm, '<li>$1</li>');
  html = html.replace(/(<li>.*?<\/li>\n?)+/g, (match) => {
    if (!match.startsWith('<ul')) {
      return `<ol class="list-decimal pl-5 my-2 space-y-1">${match}</ol>`;
    }
    return match;
  });

  // Blockquotes
  html = html.replace(/^> (.+)$/gm, '<blockquote class="border-l-4 border-accent pl-3 text-muted my-2">$1</blockquote>');

  // Horizontal rules
  html = html.replace(/^---+\s*$/gm, '<hr class="border-accent2 my-3">');

  // Paragraphs (only if no HTML tags already present)
  if (!html.startsWith('<')) {
    html = html.replace(/\n\n/g, '</p><p>');
    html = `<p>${html}</p>`;
  }

  return html;
}
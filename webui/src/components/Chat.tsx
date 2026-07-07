import { useState, useRef, useCallback } from 'preact/hooks';
import { streamChat, type Message } from '../api';
import { MessageBubble } from './Message';
import { InputArea } from './InputArea';

export function Chat() {
  const [messages, setMessages] = useState<Message[]>([]);
  const [streaming, setStreaming] = useState(false);
  const [currentAssistant, setCurrentAssistant] = useState('');
  const chatRef = useRef<HTMLDivElement>(null);
  const msgId = useRef(0);

  const scrollToBottom = useCallback(() => {
    setTimeout(() => {
      if (chatRef.current) {
        chatRef.current.scrollTop = chatRef.current.scrollHeight;
      }
    }, 10);
  }, []);

  const send = useCallback(async (text: string) => {
    if (streaming || !text.trim()) return;

    const userMsg: Message = { role: 'user', content: text, id: `u-${++msgId.current}` };
    setMessages(prev => [...prev, userMsg]);
    setStreaming(true);
    setCurrentAssistant('');
    scrollToBottom();

    let assistantText = '';
    const assistantId = `a-${++msgId.current}`;

    try {
      for await (const event of streamChat(text)) {
        switch (event.type) {
          case 'text':
            assistantText += event.data;
            setCurrentAssistant(assistantText);
            scrollToBottom();
            break;
          case 'tool_call':
            setMessages(prev => [...prev, {
              role: 'tool',
              content: `▶ ${event.data.name}`,
              id: `t-${++msgId.current}`,
            }]);
            scrollToBottom();
            break;
          case 'tool_result':
            setMessages(prev => [...prev, {
              role: 'tool',
              content: `${event.data.success ? '✓' : '✗'} ${event.data.name}: ${event.data.result.slice(0, 200)}`,
              id: `t-${++msgId.current}`,
            }]);
            scrollToBottom();
            break;
          case 'done':
            if (assistantText.trim()) {
              setMessages(prev => [...prev, {
                role: 'assistant',
                content: assistantText,
                id: assistantId,
              }]);
            }
            setCurrentAssistant('');
            setStreaming(false);
            scrollToBottom();
            break;
          case 'error':
            setMessages(prev => [...prev, {
              role: 'assistant',
              content: `Error: ${event.data}`,
              id: `e-${++msgId.current}`,
            }]);
            setStreaming(false);
            scrollToBottom();
            break;
        }
      }
    } catch (e) {
      setMessages(prev => [...prev, {
        role: 'assistant',
        content: `Error: ${e}`,
        id: `e-${++msgId.current}`,
      }]);
      setStreaming(false);
    }
  }, [streaming, scrollToBottom]);

  return (
    <div class="flex flex-col flex-1 min-h-0">
      {/* Messages */}
      <div ref={chatRef} class="flex-1 overflow-y-auto px-5 py-4 space-y-3">
        {messages.map(msg => (
          <MessageBubble key={msg.id} message={msg} />
        ))}
        {streaming && currentAssistant && (
          <div class="msg assistant">
            <div class="prose prose-invert max-w-none" dangerouslySetInnerHTML={{ __html: renderMarkdown(currentAssistant) }} />
          </div>
        )}
        {messages.length === 0 && !streaming && (
          <div class="flex items-center justify-center h-full text-muted text-sm">
            Send a message to start chatting
          </div>
        )}
      </div>

      {/* Input */}
      <InputArea onSend={send} disabled={streaming} />
    </div>
  );
}

function renderMarkdown(text: string): string {
  // Import marked dynamically for code splitting, or just use simple parsing
  // Simple markdown-like rendering for the MVP
  let html = text
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;');

  // Code blocks
  html = html.replace(/```(\w*)\n?([\s\S]*?)```/g, (_, _lang, code) =>
    `<pre class="bg-black/30 p-3 rounded-lg overflow-x-auto text-sm my-2"><code>${code.trimEnd()}</code></pre>`
  );

  // Inline code
  html = html.replace(/`([^`]+)`/g, '<code class="bg-black/30 px-1.5 py-0.5 rounded text-sm">$1</code>');

  // Bold
  html = html.replace(/\*\*([^*]+)\*\*/g, '<strong class="text-white">$1</strong>');

  // Italic
  html = html.replace(/\*([^*\n]+)\*(?!\*)/g, '<em>$1</em>');

  // Links
  html = html.replace(/\[([^\]]+)\]\(([^)]+)\)/g, '<a href="$2" target="_blank" class="text-accent hover:underline">$1</a>');

  // Unordered lists
  html = html.replace(/^[-*] (.+)$/gm, '<li>$1</li>');
  html = html.replace(/(<li>.*?<\/li>\n?)+/g, '<ul class="list-disc pl-5 my-2 space-y-1">$&</ul>');

  // Paragraphs
  html = html.replace(/\n\n/g, '</p><p>');

  return `<p>${html}</p>`;
}

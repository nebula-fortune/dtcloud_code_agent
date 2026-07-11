import { useState, useRef, useCallback, useEffect } from 'preact/hooks';
import { streamChat, fetchHistory, type Message } from '../api';
import { MessageBubble } from './Message';
import { InputArea } from './InputArea';

export function Chat() {
  const [messages, setMessages] = useState<Message[]>([]);
  const [streaming, setStreaming] = useState(false);
  const [currentAssistant, setCurrentAssistant] = useState('');
  const [toolAnnotations, setToolAnnotations] = useState<string[]>([]);
  const [elapsed, setElapsed] = useState(0);
  const abortRef = useRef<AbortController | null>(null);
  const chatRef = useRef<HTMLDivElement>(null);
  const msgId = useRef(0);
  const timerRef = useRef<number | null>(null);
  const startTimeRef = useRef(0);

  const scrollToBottom = useCallback(() => {
    setTimeout(() => {
      if (chatRef.current) {
        chatRef.current.scrollTop = chatRef.current.scrollHeight;
      }
    }, 10);
  }, []);

  const stopTimer = useCallback(() => {
    if (timerRef.current !== null) {
      clearInterval(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  const startTimer = useCallback(() => {
    startTimeRef.current = Date.now();
    setElapsed(0);
    stopTimer();
    timerRef.current = window.setInterval(() => {
      setElapsed(Math.floor((Date.now() - startTimeRef.current) / 1000));
    }, 1000);
  }, [stopTimer]);

  const formatElapsed = (seconds: number): string => {
    const m = Math.floor(seconds / 60);
    const s = seconds % 60;
    return `${m.toString().padStart(2, '0')}:${s.toString().padStart(2, '0')}`;
  };

  const stop = useCallback(() => {
    // Cancel on the server side.
    fetch('/api/chat/cancel', { method: 'POST' }).catch(() => {});
    // Cancel the client-side stream.
    if (abortRef.current) {
      abortRef.current.abort();
      abortRef.current = null;
    }
    stopTimer();
    setStreaming(false);
    // Save whatever assistant text was accumulated.
    if (currentAssistant.trim()) {
      setMessages(prev => [...prev, {
        role: 'assistant',
        content: currentAssistant + '\n\n*[已取消]*',
        id: `a-${++msgId.current}`,
      }]);
    }
    setCurrentAssistant('');
    setToolAnnotations([]);
  }, [currentAssistant, stopTimer]);

  // Load session history on mount.
  useEffect(() => {
    fetchHistory().then(history => {
      if (history.length > 0) {
        // Set msgId base to avoid colliding with history IDs.
        msgId.current = history.length;
        setMessages(history);
        scrollToBottom();
      }
    });
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  // Cleanup timer on unmount.
  useEffect(() => {
    return () => stopTimer();
  }, [stopTimer]);

  const send = useCallback(async (text: string) => {
    if (streaming || !text.trim()) return;

    const userMsg: Message = { role: 'user', content: text, id: `u-${++msgId.current}` };
    setMessages(prev => [...prev, userMsg]);
    setStreaming(true);
    setCurrentAssistant('');
    setToolAnnotations([]);
    startTimer();
    scrollToBottom();

    let assistantText = '';
    const assistantId = `a-${++msgId.current}`;
    const annotations: string[] = [];
    const abortController = new AbortController();
    abortRef.current = abortController;

    try {
      for await (const event of streamChat(text, abortController.signal)) {
        switch (event.type) {
          case 'text':
            assistantText += event.data;
            setCurrentAssistant(assistantText);
            scrollToBottom();
            break;
          case 'tool_call':
            annotations.push(`▶ ${event.data.name}`);
            setToolAnnotations([...annotations]);
            scrollToBottom();
            break;
          case 'tool_result': {
            const label = `${event.data.success ? '✓' : '✗'} ${event.data.name}`;
            annotations.push(label);
            setToolAnnotations([...annotations]);
            scrollToBottom();
            break;
          }
          case 'done':
            if (assistantText.trim()) {
              setMessages(prev => [...prev, {
                role: 'assistant',
                content: assistantText,
                id: assistantId,
              }]);
            }
            setCurrentAssistant('');
            setToolAnnotations([]);
            setStreaming(false);
            abortRef.current = null;
            stopTimer();
            scrollToBottom();
            break;
          case 'error':
            setMessages(prev => [...prev, {
              role: 'assistant',
              content: `错误: ${event.data}`,
              id: `e-${++msgId.current}`,
            }]);
            setStreaming(false);
            abortRef.current = null;
            stopTimer();
            scrollToBottom();
            break;
        }
      }
    } catch (e) {
      if ((e as Error).name === 'AbortError') {
        // User cancelled — don't add error bubble.
        return;
      }
      setMessages(prev => [...prev, {
        role: 'assistant',
        content: `错误: ${e}`,
        id: `e-${++msgId.current}`,
      }]);
      setStreaming(false);
      abortRef.current = null;
      stopTimer();
    }
  }, [streaming, scrollToBottom, startTimer, stopTimer]);

  return (
    <div class="flex flex-col flex-1 min-h-0">
      {/* Messages */}
      <div ref={chatRef} class="flex-1 overflow-y-auto px-5 py-4 space-y-3">
        {messages.map(msg => (
          <MessageBubble key={msg.id} message={msg} />
        ))}
        {streaming && (
          <div class="flex flex-col gap-2">
            {/* Timer indicator */}
            <div class="flex items-center gap-2 text-xs text-muted px-1">
              <span class="inline-block w-2 h-2 bg-green-400 rounded-full animate-pulse" />
              <span>思考中 {formatElapsed(elapsed)}</span>
            </div>
            {/* Tool annotations inline */}
            {toolAnnotations.length > 0 && (
              <div class="flex flex-wrap gap-1.5">
                {toolAnnotations.map((a, i) => (
                  <span key={i} class="text-xs text-green-400 bg-green-900/20 px-2 py-0.5 rounded font-mono">
                    {a}
                  </span>
                ))}
              </div>
            )}
            {/* Streaming text */}
            {currentAssistant && (
              <div class="bg-surface rounded-lg px-4 py-3 max-w-[80%] self-start">
                <div
                  class="prose prose-invert max-w-none text-text"
                  dangerouslySetInnerHTML={{ __html: renderMarkdown(currentAssistant) }}
                />
              </div>
            )}
          </div>
        )}
        {messages.length === 0 && !streaming && (
          <div class="flex items-center justify-center h-full text-muted text-sm">
            <div class="text-center space-y-2">
              <div class="text-4xl">👋</div>
              <div>发送消息开始对话</div>
            </div>
          </div>
        )}
      </div>

      {/* Input */}
      <InputArea onSend={send} onStop={stop} streaming={streaming} />
    </div>
  );
}

function renderMarkdown(text: string): string {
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
/// API client for the DTCloud Code Agent webui.
/// Talks to `/api/chat/stream` (SSE) for streaming chat.

export interface Message {
  role: 'user' | 'assistant' | 'tool';
  content: string;
  id: string;
}

/// A message from the server's session history.
interface HistoryMessage {
  role: string;
  content: string;
}

/// Fetch the current session's message history.
export async function fetchHistory(): Promise<Message[]> {
  try {
    const res = await fetch('/api/chat/history');
    if (!res.ok) return [];
    const data = await res.json();
    const messages: Message[] = [];
    let id = 0;
    for (const msg of (data.messages || []) as HistoryMessage[]) {
      const role = msg.role === 'user' || msg.role === 'assistant' ? msg.role : 'tool';
      if (msg.content.trim()) {
        messages.push({ role, content: msg.content, id: `h-${++id}` });
      }
    }
    return messages;
  } catch {
    return [];
  }
}

export interface Message {
  role: 'user' | 'assistant' | 'tool';
  content: string;
  id: string;
}

export type StreamEvent =
  | { type: 'text'; data: string }
  | { type: 'reasoning'; data: string }
  | { type: 'tool_call'; data: { name: string; id: string; arguments: string } }
  | { type: 'tool_result'; data: { name: string; id: string; result: string; success: boolean } }
  | { type: 'done' }
  | { type: 'error'; data: string };

/// Send a message and stream back events via SSE.
/// Pass `signal` from an AbortController to cancel the request.
export async function* streamChat(
  message: string,
  signal?: AbortSignal,
): AsyncGenerator<StreamEvent> {
  const response = await fetch('/api/chat/stream', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ message }),
    signal,
  });

  if (!response.ok) {
    yield { type: 'error', data: `HTTP ${response.status}: ${response.statusText}` };
    return;
  }

  const reader = response.body!.getReader();
  const decoder = new TextDecoder();
  let buf = '';

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buf += decoder.decode(value, { stream: true });

    const events = buf.split('\n\n');
    buf = events.pop() || '';

    for (const ev of events) {
      const lines = ev.split('\n');
      let eventType = '';
      let data = '';
      for (const ln of lines) {
        if (ln.startsWith('event:')) eventType = ln.slice(6).trim();
        else if (ln.startsWith('data:')) data = ln.slice(5).trim();
      }
      if (!eventType) continue;

      switch (eventType) {
        case 'text':
          yield { type: 'text', data };
          break;
        case 'reasoning':
          yield { type: 'reasoning', data };
          break;
        case 'tool_call':
          yield { type: 'tool_call', data: JSON.parse(data) };
          break;
        case 'tool_result':
          yield { type: 'tool_result', data: JSON.parse(data) };
          break;
        case 'done':
          yield { type: 'done' };
          break;
        case 'error':
          yield { type: 'error', data };
          break;
      }
    }
  }
}

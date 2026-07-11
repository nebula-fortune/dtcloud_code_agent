import type { Message, StreamEvent } from "../types";

interface HistoryResponse {
  messages: Array<{ role: string; content: string }>;
}

export async function fetchHistory(): Promise<Message[]> {
  try {
    const res = await fetch("/api/chat/history");
    if (!res.ok) return [];
    const data: HistoryResponse = await res.json();
    const messages: Message[] = [];
    let id = 0;
    for (const msg of data.messages || []) {
      const role = msg.role === "user" || msg.role === "assistant" ? msg.role : "tool";
      if (msg.content.trim()) {
        messages.push({ role, content: msg.content, id: `h-${++id}` });
      }
    }
    return messages;
  } catch {
    return [];
  }
}

export async function* streamChat(
  message: string,
  signal?: AbortSignal
): AsyncGenerator<StreamEvent> {
  const response = await fetch("/api/chat/stream", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ message }),
    signal,
  });

  if (!response.ok) {
    yield { type: "error", data: `HTTP ${response.status}: ${response.statusText}` };
    return;
  }

  const reader = response.body!.getReader();
  const decoder = new TextDecoder();
  let buf = "";

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buf += decoder.decode(value, { stream: true });

    const events = buf.split("\n\n");
    buf = events.pop() || "";

    for (const ev of events) {
      const lines = ev.split("\n");
      let eventType = "";
      let data = "";
      for (const ln of lines) {
        if (ln.startsWith("event:")) eventType = ln.slice(6).trim();
        else if (ln.startsWith("data:")) data = ln.slice(5).trim();
      }
      if (!eventType) continue;

      switch (eventType) {
        case "text":
          yield { type: "text", data };
          break;
        case "reasoning":
          yield { type: "reasoning", data };
          break;
        case "tool_call":
          yield { type: "tool_call", data: JSON.parse(data) };
          break;
        case "tool_result":
          yield { type: "tool_result", data: JSON.parse(data) };
          break;
        case "done":
          yield { type: "done" };
          break;
        case "error":
          yield { type: "error", data };
          break;
      }
    }
  }
}

export async function cancelChat(): Promise<void> {
  await fetch("/api/chat/cancel", { method: "POST" }).catch(() => {});
}

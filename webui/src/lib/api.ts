import type { Message, StreamEvent } from "../types";

interface HistoryResponse {
  messages: Array<{ role: string; content: string }>;
}

const SESSION_HEADER = "X-Session-Id";

export async function fetchMode(sessionId?: string): Promise<"build" | "plan"> {
  const headers = sessionId ? { [SESSION_HEADER]: sessionId } : undefined;
  const res = await fetch("/api/mode", { headers });
  if (!res.ok) throw new Error(`mode: HTTP ${res.status}`);
  const data = (await res.json()) as { mode?: string };
  return data.mode === "plan" ? "plan" : "build";
}

export async function setMode(sessionId: string, mode: "build" | "plan"): Promise<"build" | "plan"> {
  const res = await fetch("/api/mode", {
    method: "POST",
    headers: { "Content-Type": "application/json", [SESSION_HEADER]: sessionId },
    body: JSON.stringify({ mode }),
  });
  if (!res.ok) {
    const detail = await res.text().catch(() => "");
    throw new Error(detail || `mode: HTTP ${res.status}`);
  }
  return mode;
}

/** Create a new session on the server. Returns the new session id. */
export async function newSession(): Promise<string> {
  const res = await fetch("/api/session/new", { method: "POST" });
  if (!res.ok) throw new Error(`session/new HTTP ${res.status}`);
  const data = await res.json();
  if (!data.session_id) throw new Error("session/new: no session_id");
  return data.session_id as string;
}

/**
 * Fetch the list of live sessions the server is currently tracking.
 *
 * The webui sidebar calls this to populate the "Sessions" picker —
 * the server returns the in-memory SessionManager's view (not the
 * persisted history), so newly created sessions appear immediately
 * and dropped ones disappear after eviction. The list is unsorted
 * (the server doesn't promise ordering) and may be empty if no
 * browser tab is currently active.
 */
export async function fetchSessions(): Promise<string[]> {
  const res = await fetch("/api/sessions", { credentials: "include" });
  if (!res.ok) throw new Error(`sessions: HTTP ${res.status}`);
  const data = (await res.json()) as { sessions?: string[] };
  return data.sessions ?? [];
}

export async function fetchHistory(sessionId: string): Promise<Message[]> {
  try {
    const res = await fetch("/api/chat/history", { headers: { [SESSION_HEADER]: sessionId } });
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
  sessionId: string,
  message: string,
  signal?: AbortSignal
): AsyncGenerator<StreamEvent> {
  const response = await fetch("/api/chat/stream", {
    method: "POST",
    headers: { "Content-Type": "application/json", [SESSION_HEADER]: sessionId },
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
      // Per SSE spec, an event's data is every `data:` line joined by "\n".
      // The server (axum `Event::data()`) splits text containing "\n" into
      // multiple `data:` lines, so overwriting here would drop all but the
      // last line of multi-line deltas. Strip only the single optional
      // leading space after "data:" — never trim — so code indentation and
      // blank lines survive.
      const dataLines: string[] = [];
      for (const ln of lines) {
        const line = ln.endsWith("\r") ? ln.slice(0, -1) : ln;
        if (line.startsWith("event:")) eventType = line.slice(6).trim();
        else if (line.startsWith("data:")) {
          let v = line.slice(5);
          if (v.startsWith(" ")) v = v.slice(1);
          dataLines.push(v);
        }
      }
      const data = dataLines.join("\n");
      if (!eventType) continue;

      switch (eventType) {
        case "text": yield { type: "text", data }; break;
        case "reasoning": yield { type: "reasoning", data }; break;
        case "tool_call": yield { type: "tool_call", data: JSON.parse(data) }; break;
        case "tool_result": yield { type: "tool_result", data: JSON.parse(data) }; break;
        case "done": yield { type: "done" }; break;
        case "error": yield { type: "error", data }; break;
      }
    }
  }
}

export async function cancelChat(sessionId: string): Promise<void> {
  await fetch("/api/chat/cancel", {
    method: "POST",
    headers: { [SESSION_HEADER]: sessionId },
  }).catch(() => {});
}

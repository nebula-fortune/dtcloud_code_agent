import type { Message, SessionSummary, StreamEvent } from "../types";
import i18n from "../i18n";

interface HistoryResponse {
  messages: Array<{ seq: number; role: string; content: string; branchable: boolean }>;
}

const SESSION_HEADER = "X-Session-Id";

export async function fetchMode(sessionId?: string): Promise<"build" | "plan"> {
  const headers = sessionId ? { [SESSION_HEADER]: sessionId } : undefined;
  const res = await fetch("/api/mode", { headers });
  if (!res.ok) {
    // Attach the HTTP status so callers (useSession) can distinguish a
    // genuinely invalid session (404 → drop it) from a transient
    // network/5xx failure (keep it and retry).
    const err = new Error(`mode: HTTP ${res.status}`) as Error & { status: number };
    err.status = res.status;
    throw err;
  }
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

/** 从一条已持久化历史消息创建独立会话分支。 */
export async function branchSession(sessionId: string, throughSeq: number): Promise<string> {
  const res = await fetch("/api/session/branch", {
    method: "POST",
    headers: { "Content-Type": "application/json", [SESSION_HEADER]: sessionId },
    body: JSON.stringify({ through_seq: throughSeq }),
  });
  const data = (await res.json().catch(() => ({}))) as { session_id?: string; error?: string };
  if (!res.ok) throw new Error(data.error || i18n.t("runtime.branchHttp", { status: res.status }));
  if (!data.session_id) throw new Error(i18n.t("runtime.branchMissingId"));
  return data.session_id;
}

/**
 * 删除会话（运行时池 + 持久化历史）。
 * 返回 deleted=false 表示会话本就不存在（幂等成功）；409 表示有
 * turn 进行中删不掉，调用方可提示后重试。
 */
export async function deleteSession(sessionId: string): Promise<{ ok: boolean; deleted: boolean }> {
  const res = await fetch("/api/session", {
    method: "DELETE",
    headers: { [SESSION_HEADER]: sessionId },
  });
  if (res.status === 409) {
    throw new Error(i18n.t("sessions.deleteBusy"));
  }
  if (!res.ok) throw new Error(`session/delete HTTP ${res.status}`);
  return (await res.json()) as { ok: boolean; deleted: boolean };
}

/** 重命名会话（存储层 sessions.title，ai_named=1 阻止后续 AI 改写）。 */
export async function renameSession(sessionId: string, title: string): Promise<void> {
  const res = await fetch("/api/session", {
    method: "POST",
    headers: { "Content-Type": "application/json", [SESSION_HEADER]: sessionId },
    body: JSON.stringify({ title }),
  });
  if (!res.ok) throw new Error(`session/rename HTTP ${res.status}`);
}

/**
 * Fetch persisted session summaries merged with live runtime status.
 *
 * The webui sidebar calls this to populate the "Sessions" picker —
 * Newly created sessions appear immediately; saved sessions remain available
 * after process restart and are ordered by their latest persisted activity.
 */
export async function fetchSessions(): Promise<SessionSummary[]> {
  const res = await fetch("/api/sessions", { credentials: "include" });
  if (!res.ok) throw new Error(`sessions: HTTP ${res.status}`);
  const data = (await res.json()) as { sessions?: Array<Record<string, unknown>> };
  return (data.sessions ?? []).map((session): SessionSummary => {
    const status: SessionSummary["status"] =
      session.status === "running" || session.status === "idle" ? session.status : "saved";
    return {
      id: String(session.id ?? ""),
      taskSummary: String(session.task_summary ?? i18n.t("sessions.newSession")),
      status,
      model: String(session.model ?? ""),
      updatedAt: String(session.updated_at ?? ""),
      messageCount: Number(session.message_count ?? 0),
      turnCount: Number(session.turn_count ?? 0),
      recoveryPoint: String(session.recovery_point ?? ""),
    };
  }).filter((session) => session.id.length > 0);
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
        messages.push({
          role,
          content: msg.content,
          id: `h-${++id}`,
          seq: msg.seq,
          branchable: msg.branchable,
        });
      }
    }
    return messages;
  } catch {
    return [];
  }
}

/**
 * Parse one SSE event block (lines of a single `...\n\n` frame) into a
 * StreamEvent. Returns null when the frame has no `event:` line, and when a
 * tool_call/tool_result payload is malformed JSON — one bad event is skipped
 * (with a console.warn) instead of aborting the whole stream.
 */
function parseSseEvent(ev: string): StreamEvent | null {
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
  if (!eventType) return null;

  switch (eventType) {
    case "text": return { type: "text", data };
    case "reasoning": return { type: "reasoning", data };
    case "tool_call":
    case "tool_result": {
      try {
        return { type: eventType, data: JSON.parse(data) } as StreamEvent;
      } catch (e) {
        console.warn(`streamChat: skipping malformed ${eventType} event`, e);
        return null;
      }
    }
    case "done": return { type: "done" };
    case "error": return { type: "error", data };
    case "failover":
    case "routed":
    case "phase": {
      // 对象负载事件（此前被 default 静默丢弃，现透传 canonical）。
      try {
        return { type: eventType, data: JSON.parse(data) } as StreamEvent;
      } catch (e) {
        console.warn(`streamChat: skipping malformed ${eventType} event`, e);
        return null;
      }
    }
    default:
      // 未识别的线上事件：留痕后跳过，不中断整条流。
      console.warn("streamChat: unknown SSE event type:", eventType);
      return null;
  }
}

export function streamChat(
  sessionId: string,
  message: string,
  signal?: AbortSignal
): AsyncGenerator<StreamEvent> {
  return postChat("/api/chat/stream", sessionId, JSON.stringify({ message }), signal);
}

/**
 * 重新生成最后一个 turn：服务端就地回滚到最后一个持久化 user 行并重跑，
 * 事件流与 `/api/chat/stream` 完全同构。
 */
export function regenerateChat(
  sessionId: string,
  signal?: AbortSignal
): AsyncGenerator<StreamEvent> {
  return postChat("/api/chat/regenerate", sessionId, "{}", signal);
}

async function* postChat(
  path: string,
  sessionId: string,
  body: string,
  signal?: AbortSignal
): AsyncGenerator<StreamEvent> {
  const response = await fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/json", [SESSION_HEADER]: sessionId },
    body,
    signal,
  });
  yield* readSseStream(response);
}

async function* readSseStream(response: Response): AsyncGenerator<StreamEvent> {
  if (!response.ok) {
    yield { type: "error", data: `HTTP ${response.status}: ${response.statusText}` };
    return;
  }

  // fetch Response.body is nullable (e.g. bodyless 204); fail loudly instead
  // of crashing on a non-null assertion.
  if (!response.body) {
    throw new Error("chat/stream: response has no body");
  }
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let buf = "";
  // Index of the first byte not yet scanned for the "\n\n" delimiter. Kept so
  // each chunk only scans its new bytes instead of rescanning the whole
  // buffer (`split` per chunk made a long turn O(n²)).
  let scanFrom = 0;

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buf += decoder.decode(value, { stream: true });

    let consumed = 0;
    let sep = buf.indexOf("\n\n", scanFrom);
    while (sep !== -1) {
      const parsed = parseSseEvent(buf.slice(consumed, sep));
      if (parsed) yield parsed;
      consumed = sep + 2;
      sep = buf.indexOf("\n\n", consumed);
    }

    if (consumed > 0) {
      buf = buf.slice(consumed);
    }
    // Whatever is left holds no complete delimiter, so only the final byte can
    // still start one straddling the next chunk boundary. Resuming there keeps
    // long frames linear too.
    scanFrom = Math.max(0, buf.length - 1);
  }

  // The server's last event may not end with the blank-line delimiter;
  // flush whatever is left in the buffer so it isn't silently dropped.
  if (buf.trim()) {
    const parsed = parseSseEvent(buf);
    if (parsed) yield parsed;
  }
}

/** 查询当前会话是否有未完成的 turn（中断/取消留下的 pending 标记）。 */
export async function fetchPendingTurn(
  sessionId: string,
): Promise<{ input: string; started_at: string } | null> {
  const res = await fetch("/api/chat/pending", { headers: { [SESSION_HEADER]: sessionId } });
  if (!res.ok) throw new Error(`pending turn: HTTP ${res.status}`);
  const data = (await res.json()) as { pending?: { input: string; started_at: string } | null };
  return data.pending ?? null;
}

/** 注入与 REPL /resume 等价的恢复提示消息；返回是否确实注入。 */
export async function resumeTurn(sessionId: string): Promise<boolean> {
  const res = await fetch("/api/chat/resume", {
    method: "POST",
    headers: { [SESSION_HEADER]: sessionId },
  });
  if (!res.ok) throw new Error(`resume turn: HTTP ${res.status}`);
  const data = (await res.json().catch(() => ({}))) as { resumed?: boolean };
  return data.resumed === true;
}

export interface CheckpointEntry {
  id: string;
  ts: string;
  cwd: string;
  head: string;
  summary: string;
}

/** 创建任务级恢复点（git tag + 元数据）。 */
export async function createCheckpoint(sessionId: string, summary: string): Promise<CheckpointEntry> {
  const res = await fetch("/api/checkpoint", {
    method: "POST",
    headers: { "Content-Type": "application/json", [SESSION_HEADER]: sessionId },
    body: JSON.stringify({ summary }),
  });
  const data = (await res.json().catch(() => ({}))) as { checkpoint?: CheckpointEntry; error?: string };
  if (!res.ok || !data.checkpoint) throw new Error(data.error || `checkpoint: HTTP ${res.status}`);
  return data.checkpoint;
}

/** 列出当前仓库的恢复点（新→旧）。 */
export async function listCheckpoints(sessionId: string): Promise<CheckpointEntry[]> {
  const res = await fetch("/api/checkpoint", { headers: { [SESSION_HEADER]: sessionId } });
  const data = (await res.json().catch(() => ({}))) as { checkpoints?: CheckpointEntry[] };
  if (!res.ok) throw new Error(`checkpoint list: HTTP ${res.status}`);
  return data.checkpoints ?? [];
}

/** 回滚到恢复点（丢弃其后的所有提交）；confirm 必须显式为 true。 */
export async function restoreCheckpoint(sessionId: string, id: string, confirm: boolean): Promise<CheckpointEntry> {
  const res = await fetch("/api/checkpoint/restore", {
    method: "POST",
    headers: { "Content-Type": "application/json", [SESSION_HEADER]: sessionId },
    body: JSON.stringify({ id, confirm }),
  });
  const data = (await res.json().catch(() => ({}))) as { checkpoint?: CheckpointEntry; error?: string };
  if (!res.ok || !data.checkpoint) throw new Error(data.error || `checkpoint restore: HTTP ${res.status}`);
  return data.checkpoint;
}

export interface WatchRun {
  seq: number;
  command: string;
  passed: boolean | null;
  elapsed_secs: number;
  output_tail: string;
  error: string | null;
}

export interface WatchStatus {
  active: boolean;
  command: string;
  runs: WatchRun[];
}

/** 启动 watch（文件变更自动执行 command）；已有 watch 会被替换。 */
export async function startWatch(sessionId: string, command: string): Promise<{ active: boolean; command: string; replaced: boolean }> {
  const res = await fetch("/api/watch", {
    method: "POST",
    headers: { "Content-Type": "application/json", [SESSION_HEADER]: sessionId },
    body: JSON.stringify({ command }),
  });
  const data = (await res.json().catch(() => ({}))) as { active?: boolean; command?: string; replaced?: boolean; error?: string };
  if (!res.ok) throw new Error(data.error || `watch: HTTP ${res.status}`);
  return { active: data.active ?? true, command: data.command ?? command, replaced: data.replaced ?? false };
}

/** 查询 watch 状态（命令 + 最近执行记录）。 */
export async function watchStatus(): Promise<WatchStatus> {
  const res = await fetch("/api/watch");
  if (!res.ok) throw new Error(`watch status: HTTP ${res.status}`);
  const data = (await res.json()) as WatchStatus;
  return { active: data.active, command: data.command, runs: data.runs ?? [] };
}

/** 停止 watch（幂等）。 */
export async function stopWatch(sessionId: string): Promise<void> {
  await fetch("/api/watch/off", { method: "POST", headers: { [SESSION_HEADER]: sessionId } });
}

export async function cancelChat(sessionId: string): Promise<void> {
  await fetch("/api/chat/cancel", {
    method: "POST",
    headers: { [SESSION_HEADER]: sessionId },
  }).catch(() => {});
}

export async function clearChat(sessionId: string): Promise<void> {
  const res = await fetch("/api/chat/clear", {
    method: "POST",
    headers: { "X-Session-ID": sessionId },
  });
  if (!res.ok) throw new Error(`clear chat failed: ${res.status}`);
}

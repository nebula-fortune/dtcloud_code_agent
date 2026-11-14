import type { ChatStreamEvent } from "./chat";
import type { TurnSummary } from "./turn";

/**
 * daemon 连接面契约（Batch 7.2 M4，RFC §D3 Desktop 行 + §D8 M4 行）。
 *
 * daemon wire 上有两种承载，事件形状同一：
 * - IPC/TCP 的 HTTP SSE（`/api/chat/stream`，axum 0.8 只写 LF 帧尾）；
 * - Desktop Tauri `chat-event`（Rust 桥已映射为同形状 {event_type, data}）。
 * 本模块把两者收敛进 canonical [`ChatStreamEvent`]，供两端适配器复用；
 * 与 core `daemon_client::parse_frame` 互为镜像（改线格式时两边同改）。
 */

/** `[daemon].mode`：连接模式。默认 `in_process`（现状本进程直调）。 */
export const DAEMON_CONNECTION_MODES = ["in_process", "shared"] as const;
export type DaemonConnectionMode = (typeof DAEMON_CONNECTION_MODES)[number];

export function isDaemonConnectionMode(value: unknown): value is DaemonConnectionMode {
  return (
    typeof value === "string" &&
    (DAEMON_CONNECTION_MODES as readonly string[]).includes(value)
  );
}

/**
 * daemon `/api/sessions` 的单条会话摘要。shared 模式（daemon 返回）与
 * in_process 模式（本地 session_store 手工映射）两路径同构——消费端无需
 * 分模式处理。
 */
export interface DaemonSessionSummary {
  id: string;
  /** AI 标题或首条消息预览（title 为空时取 preview，服务端已合并）。 */
  task_summary: string;
  /** "idle"/"running"/"saved"；in_process 恒为 "saved"。 */
  status: string;
  model: string;
  updated_at: string;
  message_count: number;
  turn_count: number;
  recovery_point: string;
}

/** daemon 会话列表响应（`{"sessions": [...]}`）。 */
export interface DaemonSessionsResponse {
  sessions: DaemonSessionSummary[];
}

/** 一个 SSE 线帧（event 名 + data 文本；data 多行以 "\n" 连接）。 */
export interface DaemonSseWireFrame {
  event: string;
  data: string;
}

/**
 * daemon wire 事件 → canonical 事件。与 core `daemon_client::parse_frame`
 * 互为镜像；JSON 负载损坏时返回 null（调用方跳过该帧，不断流）。
 */
export function parseDaemonWireEvent(
  eventType: string,
  data: string,
): ChatStreamEvent | null {
  if (!eventType) return null;
  switch (eventType) {
    case "text":
    case "reasoning":
    case "error":
      return { type: eventType, data };
    case "done":
      return { type: "done" };
    case "failover":
    case "routed":
    case "phase": {
      try {
        return { type: eventType, data: JSON.parse(data) } as ChatStreamEvent;
      } catch (error) {
        console.warn(`[daemon-protocol] bad ${eventType} payload:`, data, error);
        return null;
      }
    }
    case "turn_summary": {
      try {
        return { type: "turn_summary", data: JSON.parse(data) as TurnSummary };
      } catch (error) {
        console.warn("[daemon-protocol] bad turn_summary payload:", data, error);
        return null;
      }
    }
    case "tool_call":
    case "tool_result": {
      try {
        const parsed: unknown = JSON.parse(data);
        // wire 负载由 Rust serde 产出、字段恒齐；形状不符按坏负载丢弃（与
        // 本函数契约一致）。canonical union 的 tool 负载是严格类型。
        const record = parsed as Record<string, unknown> | null;
        const stringsOk =
          typeof record?.name === "string" && typeof record?.id === "string";
        const shapeOk =
          eventType === "tool_call"
            ? stringsOk && typeof record?.arguments === "string"
            : stringsOk &&
              typeof record?.result === "string" &&
              typeof record?.success === "boolean";
        if (!shapeOk) {
          console.warn(`[daemon-protocol] bad ${eventType} payload:`, data);
          return null;
        }
        return { type: eventType, data: parsed } as ChatStreamEvent;
      } catch (error) {
        console.warn(`[daemon-protocol] bad ${eventType} payload:`, data, error);
        return null;
      }
    }
    default:
      return null;
  }
}

/**
 * 从 SSE 缓冲抽取完整帧（原地消费已成帧字节，返回剩余部分）。
 *
 * 帧尾兼容两种终结符：`\n\n`（axum 0.8 的 sse::Event 实际只写 LF）与
 * `\r\n\r\n`（标准 CRLF 服务器），取先出现者；`\r\n\r\n` 内部两个 `\n`
 * 不相邻，LF 扫描不会误切 CRLF 输入。keep-alive 注释帧（无 event: 行）
 * 被消费但不产出。语义与 core `daemon_client::drain_sse_frames` 一致。
 */
export function drainDaemonSseFrames(buffer: string): {
  frames: DaemonSseWireFrame[];
  rest: string;
} {
  const frames: DaemonSseWireFrame[] = [];
  let rest = buffer;
  for (;;) {
    const lf = rest.indexOf("\n\n");
    const crlf = rest.indexOf("\r\n\r\n");
    let end = -1;
    if (lf !== -1 && crlf !== -1) end = Math.min(lf + 2, crlf + 4);
    else if (lf !== -1) end = lf + 2;
    else if (crlf !== -1) end = crlf + 4;
    if (end === -1) break;
    const raw = rest.slice(0, end);
    rest = rest.slice(end);
    let event = "";
    const dataLines: string[] = [];
    for (const ln of raw.split("\n")) {
      const line = ln.endsWith("\r") ? ln.slice(0, -1) : ln;
      if (line.startsWith("event:")) event = line.slice(6).trim();
      else if (line.startsWith("data:")) {
        let v = line.slice(5);
        if (v.startsWith(" ")) v = v.slice(1);
        dataLines.push(v);
      }
    }
    if (event) frames.push({ event, data: dataLines.join("\n") });
  }
  return { frames, rest };
}

/**
 * 便捷组合：SSE 文本块 → canonical 事件。HTTP 传输层（WebUI/未来 Desktop
 * HTTP 面）逐块喂入即可；`rest` 保留未成帧尾部，与后续块拼接后再次调用。
 */
export function parseDaemonSseChunk(buffer: string): {
  events: ChatStreamEvent[];
  rest: string;
} {
  const { frames, rest } = drainDaemonSseFrames(buffer);
  const events: ChatStreamEvent[] = [];
  for (const frame of frames) {
    const parsed = parseDaemonWireEvent(frame.event, frame.data);
    if (parsed) events.push(parsed);
  }
  return { events, rest };
}

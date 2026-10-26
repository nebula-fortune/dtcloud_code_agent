import type { TurnSummary } from "./turn";

export interface Message {
  role: "user" | "assistant" | "tool";
  content: string;
  id: string;
  /** 持久层消息序号；仅已保存的历史消息具备，可作为分支边界（webui）。 */
  seq?: number;
  branchable?: boolean;
}

export interface ToolAnnotation {
  id: string;
  label: string;
  type: "call" | "result";
  success?: boolean;
  /** 调用开始时间戳(Date.now),仅 call 时有值,用于实时显示运行中工具的耗时。
   * result 时由 useChatCore 计算出 duration 后回填,前端可读 a.startedAt 和
   * Date.now() 差值渲染。*/
  startedAt?: number;
  /** 工具执行耗时(毫秒),result 时由 useChatCore 填入。 */
  durationMs?: number;
  /** 工具失败时的简短原因，保留给时间线诊断。 */
  summary?: string;
}

/** 工具事件负载。SSE 端字段齐全；Tauri 端旧负载可能缺 id/name，由归约层兜底。 */
export interface ToolEventData {
  id?: string;
  name?: string;
  arguments?: string;
  result?: string;
  success?: boolean;
  summary?: string;
}

/**
 * 跨端统一的流式事件（canonical）。两端传输层各自把线上事件适配成该联合：
 * webui 的 SSE 解析产物是它的子类型可直接透传；desktop 的 Tauri 原始事件
 * {event_type, data: string} 由适配器 JSON.parse 后转换，坏负载在适配器丢弃。
 *
 * M4 收敛（RFC §D3/§D8）：failover / routed 原本就在 daemon wire 上
 * （serve stream_event_to_sse、desktop stream_event_payload 都转发），
 * 此处补全为 canonical 成员——面板可选择性消费，未知成员由消费方忽略。
 */
export type ChatStreamEvent =
  | { type: "text"; data: string }
  | { type: "reasoning"; data: string }
  | { type: "tool_call"; data: ToolEventData }
  | { type: "tool_result"; data: ToolEventData }
  | { type: "turn_summary"; data: TurnSummary }
  | { type: "done" }
  | { type: "error"; data: string }
  | { type: "failover"; data: FailoverEventData }
  | { type: "routed"; data: RoutedEventData };

/** 阶段 45：降级链切换了模型（首选失败 → 备选接管）。 */
export interface FailoverEventData {
  from: string;
  to: string;
  reason: string;
}

/** 阶段 46：能力漏斗路由选中了模型（turn 开始时）。 */
export interface RoutedEventData {
  to: string;
  tier: string;
  /** 是否因附件/上下文门控（如 vision 图片）命中。 */
  gate: boolean;
}

export interface ChatSendContext<TMeta = unknown> {
  /** webui 的会话 id；desktop 由后端隐式管理会话，为 undefined。 */
  sessionId?: string;
  /** 端特有元数据（如 desktop 的 mode / workspace 指纹 / 上下文文件）。 */
  meta?: TMeta;
  /** 本地停止信号；触发后传输层必须尽快结束事件迭代。 */
  signal: AbortSignal;
}

/** 未完成 turn 的恢复提示（进程中断/取消留下的 pending 标记）。 */
export interface PendingTurnInfo {
  /** 原输入（后端截断前 200 字符）。 */
  input: string;
  /** 开始时间（RFC3339）。 */
  started_at: string;
}

/**
 * 聊天传输层抽象：useChatCore 只面向该接口，两端各提供适配器
 * （webui 封装 SSE fetch，desktop 封装 Tauri IPC + 事件桥接）。
 */
export interface ChatTransport<TMeta = unknown> {
  /** 拉取持久化历史；无持久化历史的端可不实现。 */
  loadHistory?: (sessionId: string) => Promise<Message[]>;
  /** 发起一轮对话，以 async iterable 推送 canonical 事件。 */
  send: (message: string, ctx: ChatSendContext<TMeta>) => AsyncIterable<ChatStreamEvent>;
  /** 取消当前 turn（后端层面）；失败不应阻断调用方本地清理。 */
  cancel: (sessionId?: string) => Promise<void>;
  /** 清空会话历史（/clear）；无服务端清空的端可不实现。 */
  clear?: (sessionId?: string) => Promise<void>;
  /** 查询未完成的 turn（恢复提示条）；无持久化标记的端可不实现。 */
  loadPendingTurn?: (sessionId?: string) => Promise<PendingTurnInfo | null>;
  /** 注入恢复提示消息（REPL /resume 等价物）；返回是否确实注入。 */
  resumeTurn?: (sessionId?: string) => Promise<boolean>;
}

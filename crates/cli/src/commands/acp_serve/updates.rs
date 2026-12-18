//! `StreamEvent` → ACP `session/update` 的纯投影（batch14 RFC S2）。
//!
//! 形状对照本机 `@deepseek-ai/dsh-acp`（MIT）的 `src/updates.ts` 与官方
//! `@agentclientprotocol/sdk` 的 zod schema：
//!
//! - 文本/思考增量：`agent_message_chunk` / `agent_thought_chunk`，共用同一
//!   `messageId`，content 是 `{ "type": "text", "text": ... }`；
//! - 工具开始：`tool_call{ toolCallId, title, kind, status:"in_progress", rawInput }`；
//! - 工具结束：`tool_call_update{ toolCallId, status:"completed"|"failed",
//!   content:[{ "type":"content", "content":{ "type":"text", "text": ... } }] }`。
//!
//! 分片合并：模型每 token 一个 `TextDelta`，直发会把宿主渲染队列打满。这里按
//! 「≥ 阈值字节」或「≥ 一个刷新间隔」或「chunk 类型切换」三种条件冲出，
//! 顺序严格保持。

use serde_json::{json, Value};
use std::time::Duration;

/// 攒够这么多字节就冲一次。
pub(super) const FLUSH_THRESHOLD_BYTES: usize = 512;

/// 内容不满阈值时的最长驻留时间（调用方用 ticker 驱动）。
pub(super) const FLUSH_INTERVAL: Duration = Duration::from_millis(16);

/// 增量属于正文还是思考（两者在 ACP 里是不同的 update 类型，不能混在一条里）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChunkKind {
    Message,
    Thought,
}

impl ChunkKind {
    fn session_update(self) -> &'static str {
        match self {
            Self::Message => "agent_message_chunk",
            Self::Thought => "agent_thought_chunk",
        }
    }
}

/// 按条合并流式增量，并在工具/结束时把积压冲出去。
pub(super) struct UpdateProjector {
    message_id: String,
    pending_kind: Option<ChunkKind>,
    pending: String,
}

impl UpdateProjector {
    pub(super) fn new(message_id: impl Into<String>) -> Self {
        Self {
            message_id: message_id.into(),
            pending_kind: None,
            pending: String::new(),
        }
    }

    /// 追加一段增量，返回本次需要立刻发出的 update（可能为空）。
    pub(super) fn push(&mut self, kind: ChunkKind, text: &str) -> Vec<Value> {
        if text.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        // 类型切换必须先冲，否则正文和思考会被并进同一条 chunk。
        if self.pending_kind.is_some_and(|pending| pending != kind) {
            out.extend(self.flush());
        }
        self.pending_kind = Some(kind);
        self.pending.push_str(text);
        if self.pending.len() >= FLUSH_THRESHOLD_BYTES {
            out.extend(self.flush());
        }
        out
    }

    /// 冲出积压内容（按当前类型生成一条 update）。
    pub(super) fn flush(&mut self) -> Vec<Value> {
        let Some(kind) = self.pending_kind.take() else {
            return Vec::new();
        };
        let text = std::mem::take(&mut self.pending);
        if text.is_empty() {
            return Vec::new();
        }
        vec![json!({
            "sessionUpdate": kind.session_update(),
            "messageId": self.message_id,
            "content": { "type": "text", "text": text }
        })]
    }

    pub(super) fn has_pending(&self) -> bool {
        self.pending_kind.is_some() && !self.pending.is_empty()
    }
}

/// 配置项（模型等）变更通知。
pub(super) fn config_option_update(config_options: Vec<Value>) -> Value {
    json!({
        "sessionUpdate": "config_option_update",
        "configOptions": config_options
    })
}

/// 当前权限模式变更通知（session/set_mode 后推给宿主）。
pub(super) fn current_mode_update(mode_id: &str) -> Value {
    json!({
        "sessionUpdate": "current_mode_update",
        "currentModeId": mode_id
    })
}

/// 工具开始的 `tool_call`。`kind` 按工具名归一（ACP 的 ToolKind 枚举）。
pub(super) fn tool_call_update(name: &str, id: &str, arguments: &str) -> Value {
    json!({
        "sessionUpdate": "tool_call",
        "toolCallId": id,
        "title": name,
        "kind": tool_kind(name),
        "status": "in_progress",
        // 模型给的参数是字符串；能解析成 JSON 就原样给结构化，否则保留原文。
        "rawInput": parse_arguments(arguments)
    })
}

/// 工具结束的 `tool_call_update`。失败也要发，宿主据此把卡片标红。
pub(super) fn tool_result_update(name: &str, id: &str, result: &str, success: bool) -> Value {
    json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": id,
        "title": name,
        "status": if success { "completed" } else { "failed" },
        "content": [{
            "type": "content",
            "content": { "type": "text", "text": result }
        }]
    })
}

/// 工具名 → ACP `ToolKind`（不认识的归 `other`，与 dsh 的行为一致）。
pub(super) fn tool_kind(name: &str) -> &'static str {
    match name {
        "read_file" | "read_image" | "read_symbol" | "open_file" | "ls" | "dirs"
        | "list_symbols" => "read",
        "write_file" | "edit_file" | "apply_patch" | "search_replace" | "ast_edit" | "auto_fix" => {
            "edit"
        }
        "move_file" => "move",
        "grep" | "glob" | "ast_find" | "ast_search" | "find_references" | "ranked_find"
        | "repo_map" | "blast_radius" | "file_deps" | "trace_callees" | "trace_callers"
        | "trace_chain" | "lsp_query" | "web_search" => "search",
        "Bash" | "tests" | "dtcloud_validate" | "dtframe_validate" | "dtcloud_server"
        | "dtframe_server" | "service_ready" => "execute",
        "web_fetch" => "fetch",
        _ => "other",
    }
}

/// 工具参数：合法 JSON 就给结构化值，否则给原始字符串（dsh 同样处理）。
fn parse_arguments(arguments: &str) -> Value {
    serde_json::from_str::<Value>(arguments)
        .unwrap_or_else(|_| Value::String(arguments.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_chunks_merge_until_threshold() {
        let mut projector = UpdateProjector::new("m1");
        assert!(projector.push(ChunkKind::Message, "hello ").is_empty());
        assert!(projector.push(ChunkKind::Message, "world").is_empty());
        assert!(projector.has_pending());

        let flushed = projector.flush();
        assert_eq!(flushed.len(), 1);
        assert_eq!(flushed[0]["sessionUpdate"], "agent_message_chunk");
        assert_eq!(flushed[0]["messageId"], "m1");
        assert_eq!(flushed[0]["content"]["text"], "hello world");
        assert!(!projector.has_pending());
    }

    #[test]
    fn reaching_threshold_flushes_immediately() {
        let mut projector = UpdateProjector::new("m2");
        let big = "x".repeat(FLUSH_THRESHOLD_BYTES);
        let flushed = projector.push(ChunkKind::Message, &big);
        assert_eq!(flushed.len(), 1);
        assert_eq!(flushed[0]["content"]["text"], big);
    }

    #[test]
    fn switching_kind_flushes_the_previous_chunk_first() {
        let mut projector = UpdateProjector::new("m3");
        assert!(projector.push(ChunkKind::Message, "answer").is_empty());
        let flushed = projector.push(ChunkKind::Thought, "hmm");
        assert_eq!(flushed.len(), 1, "正文要先出，思考随后");
        assert_eq!(flushed[0]["sessionUpdate"], "agent_message_chunk");
        assert_eq!(flushed[0]["content"]["text"], "answer");

        let tail = projector.flush();
        assert_eq!(tail[0]["sessionUpdate"], "agent_thought_chunk");
        assert_eq!(tail[0]["content"]["text"], "hmm");
    }

    #[test]
    fn empty_delta_is_ignored() {
        let mut projector = UpdateProjector::new("m4");
        assert!(projector.push(ChunkKind::Message, "").is_empty());
        assert!(!projector.has_pending());
        assert!(projector.flush().is_empty());
    }

    #[test]
    fn tool_call_carries_parsed_input_and_kind() {
        let update = tool_call_update("Bash", "call-1", "{\"command\":\"ls -la\"}");
        assert_eq!(update["sessionUpdate"], "tool_call");
        assert_eq!(update["toolCallId"], "call-1");
        assert_eq!(update["title"], "Bash");
        assert_eq!(update["kind"], "execute");
        assert_eq!(update["status"], "in_progress");
        assert_eq!(update["rawInput"]["command"], "ls -la");
    }

    #[test]
    fn tool_call_keeps_malformed_arguments_as_text() {
        let update = tool_call_update("Bash", "call-2", "not json");
        assert_eq!(update["rawInput"], "not json");
    }

    #[test]
    fn tool_result_maps_success_and_failure() {
        let ok = tool_result_update("read_file", "call-3", "file body", true);
        assert_eq!(ok["sessionUpdate"], "tool_call_update");
        assert_eq!(ok["status"], "completed");
        assert_eq!(ok["content"][0]["type"], "content");
        assert_eq!(ok["content"][0]["content"]["text"], "file body");

        let failed = tool_result_update("read_file", "call-4", "denied", false);
        assert_eq!(failed["status"], "failed");
    }

    #[test]
    fn tool_kind_covers_every_builtin_family() {
        assert_eq!(tool_kind("read_file"), "read");
        assert_eq!(tool_kind("edit_file"), "edit");
        assert_eq!(tool_kind("move_file"), "move");
        assert_eq!(tool_kind("grep"), "search");
        assert_eq!(tool_kind("Bash"), "execute");
        assert_eq!(tool_kind("web_fetch"), "fetch");
        // 未知工具回落到 other，而不是让宿主拿到非法枚举值。
        assert_eq!(tool_kind("dtcloud_scaffold"), "other");
    }
}

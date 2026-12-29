//! task-run v2 共享协议：任务 payload 与事件信封的类型、解析与构造。
//!
//! spawn 侧（`agent/subagent.rs`）与消费侧（CLI `task-run`）共用本模块，
//! 避免两侧字段漂移。对应 M0 RFC D-01 §3（`docs/plans/m0_rfc_d01_background_subagents.md`）
//! 与 2026-12 开发计划 15.2a 工作包。
//!
//! 兼容性约定：
//! - payload 解析接受三种历史形态（对象 v2 / 对象 v1 / 字符串双重编码的 v1），
//!   spawn 侧一律产出 v2；
//! - 事件信封带 `nonce`（spawn 时刻生成）与单调 `seq`，消费侧按 `task_id`
//!   + `nonce` 过滤，杜绝跨任务串台与重放竞态；
//! - 反序列化**不**拒绝未知字段——旧进程读到新字段必须忽略而不是炸掉。

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 当前 payload schema 版本。
pub const SCHEMA_VERSION: u32 = 2;

/// done 事件里 `result.reply` 的上限（字符）。超限截断并附注记；
/// 全文找回走 truncate 的 `artifact://` 链路（read_file 读回），不在
/// 事件文件里承载。
pub const REPLY_MAX_CHARS: usize = 64 * 1024;

/// 事件类型常量。
pub const EVENT_DONE: &str = "done";
pub const EVENT_BLOCKED: &str = "blocked";
pub const EVENT_CANCELLED: &str = "cancelled";
pub const EVENT_ERROR: &str = "error";

/// v2 任务 payload：task-run 启动时刻的完整执行契约。
///
/// 信任语义（D-01 §3）：`workspace.trusted` 是 **spawn 时刻**的快照，
/// task-run 启动时重新校验——快照受信而当前不受信 → 拒绝执行
/// （fail-closed）；快照不受信则照常运行，但不受信工作区的敏感配置
/// 段已被 config loader 整段忽略（15.0a 的收口），天然无提权面。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskPayloadV2 {
    pub schema_version: u32,
    /// 每任务随机 id（16 hex）。事件信封回显，父侧凭此去重/防重放。
    pub nonce: String,
    /// 实际任务指令。
    pub task: String,
    pub parent: ParentRef,
    pub agent: AgentSpec,
    pub workspace: WorkspaceSpec,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParentRef {
    /// 父会话 id；inbox 目录名由此消毒派生。
    pub session_id: String,
    /// 父侧子代理嵌套深度（顶层 agent = 0）。
    #[serde(default)]
    pub depth: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSpec {
    /// 内置角色名或自定义代理声明名。
    pub role: String,
    /// 自定义代理声明名（`declaration` 有值时 task-run 从
    /// `agents::load_all()` 解析提示词/模型/工具子集）。
    #[serde(default)]
    pub declaration: Option<String>,
    /// 模型覆盖（来自声明或显式指定）。
    #[serde(default)]
    pub model: Option<String>,
    /// 推理力度（预留；16.2a 路由 v2 落地前 task-run 不消费）。
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    /// 工具子集（canonical 名单；None = 不限制）。
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    /// steps 上限；None = 用本机配置默认。
    #[serde(default)]
    pub max_steps: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceSpec {
    /// spawn 时刻的父进程 cwd（task-run 继承同一路径）。
    #[serde(default)]
    pub root: Option<String>,
    /// spawn 时刻的工作区信任快照（路径级）。
    #[serde(default = "default_true")]
    pub trusted: bool,
}

fn default_true() -> bool {
    true
}

/// 从任务文件 JSON 解析出可执行的 payload。
///
/// 接受形态：
/// - v2：`payload` 为带 `schema_version = 2` 的对象；
/// - v1 对象：无 `schema_version` 的 `{task, role}`；
/// - v1 双重编码：`payload` 是 JSON 字符串（旧 spawn 侧把 payload
///   `.to_string()` 后塞进 `"payload"` 字段，task_run 曾因此拿到空提示词）。
///
/// `fallback_task_id`：文件缺 `id` 字段时使用（task-run 的 id 来自 CLI
/// 参数；spawn 侧写入的文件自带 id）。
pub fn parse_task_payload(file: &Value, fallback_task_id: &str) -> Result<ParsedTask, String> {
    let task_id = file
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| fallback_task_id.to_string());
    let parent_id = file
        .get("parent_id")
        .and_then(|v| v.as_str())
        .unwrap_or("root")
        .to_string();

    let raw_payload = file.get("payload").cloned().unwrap_or(Value::Null);
    // 双重编码兼容：字符串 payload 先展开成 JSON。
    let payload_value = match &raw_payload {
        Value::String(s) => serde_json::from_str::<Value>(s)
            .map_err(|e| format!("double-encoded payload is not valid JSON: {e}"))?,
        other => other.clone(),
    };

    let payload = match payload_value.get("schema_version").and_then(|v| v.as_u64()) {
        Some(2) => serde_json::from_value::<TaskPayloadV2>(payload_value)
            .map_err(|e| format!("invalid v2 payload: {e}"))?,
        Some(other) => {
            return Err(format!(
                "unsupported payload schema_version {other}; expected 2"
            ))
        }
        None => {
            // v1：{task, role}。缺 task 视为空提示词（旧行为）。
            let task = payload_value
                .get("task")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let role = payload_value
                .get("role")
                .and_then(|v| v.as_str())
                .unwrap_or("general")
                .to_string();
            TaskPayloadV2 {
                schema_version: 1,
                nonce: String::new(),
                task,
                parent: ParentRef {
                    session_id: parent_id.clone(),
                    depth: 0,
                },
                agent: AgentSpec {
                    role,
                    declaration: None,
                    model: None,
                    reasoning_effort: None,
                    tools: None,
                    max_steps: None,
                },
                workspace: WorkspaceSpec {
                    root: None,
                    trusted: true,
                },
            }
        }
    };

    Ok(ParsedTask {
        task_id,
        parent_id,
        payload,
    })
}

/// 解析结果：任务标识 + 归一化后的 payload。
#[derive(Debug, Clone)]
pub struct ParsedTask {
    pub task_id: String,
    pub parent_id: String,
    pub payload: TaskPayloadV2,
}

/// 构造 spawn 侧的 v2 payload（统一入口，保证 nonce/schema 字段齐全）。
/// parent/agent/workspace 用结构体分组传参——字段语义见各 struct 文档。
#[must_use]
pub fn build_task_payload(
    task: &str,
    parent: ParentRef,
    agent: AgentSpec,
    workspace: WorkspaceSpec,
) -> TaskPayloadV2 {
    TaskPayloadV2 {
        schema_version: SCHEMA_VERSION,
        nonce: uuid::Uuid::new_v4().simple().to_string(),
        task: task.to_string(),
        parent,
        agent,
        workspace,
    }
}

/// 事件信封公共字段。所有终态事件（done/blocked/cancelled/error）共享。
fn envelope(
    event_type: &str,
    task_id: &str,
    parent_task_id: &str,
    nonce: Option<&str>,
    seq: u64,
) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    m.insert("schema_version".into(), Value::from(SCHEMA_VERSION));
    m.insert("type".into(), Value::from(event_type));
    m.insert("task_id".into(), Value::from(task_id));
    m.insert("parent_task_id".into(), Value::from(parent_task_id));
    m.insert("nonce".into(), nonce.map_or(Value::Null, Value::from));
    m.insert("seq".into(), Value::from(seq));
    m.insert("at".into(), Value::from(chrono::Utc::now().to_rfc3339()));
    m
}

fn cap_reply(reply: &str) -> String {
    if reply.chars().count() <= REPLY_MAX_CHARS {
        return reply.to_string();
    }
    let head: String = reply.chars().take(REPLY_MAX_CHARS).collect();
    let omitted = reply.chars().count() - REPLY_MAX_CHARS;
    format!("{head}\n[... {omitted} chars omitted (event reply cap; full output via artifact:// when truncated) ...]")
}

/// done 事件：带真实回复与 usage（v2 的核心修正——旧事件只有占位
/// "Task completed successfully"）。
#[must_use]
pub fn done_event(
    task_id: &str,
    parent_task_id: &str,
    nonce: Option<&str>,
    seq: u64,
    reply: &str,
    prompt_tokens: u64,
    completion_tokens: u64,
) -> Value {
    let mut m = envelope(EVENT_DONE, task_id, parent_task_id, nonce, seq);
    m.insert(
        "result".into(),
        serde_json::json!({
            "reply": cap_reply(reply),
            "reply_truncated": reply.chars().count() > REPLY_MAX_CHARS,
            "usage": {
                "prompt_tokens": prompt_tokens,
                "completion_tokens": completion_tokens,
            },
        }),
    );
    Value::Object(m)
}

/// blocked 事件：需要人工介入（保留旧类型名，编排面兼容）。
#[must_use]
pub fn blocked_event(
    task_id: &str,
    parent_task_id: &str,
    nonce: Option<&str>,
    reason: &str,
) -> Value {
    let mut m = envelope(EVENT_BLOCKED, task_id, parent_task_id, nonce, 0);
    m.insert("reason".into(), Value::from(reason));
    Value::Object(m)
}

/// cancelled 事件：被取消（父侧取消标记 / 信号 / 预算），**不是** blocked。
#[must_use]
pub fn cancelled_event(
    task_id: &str,
    parent_task_id: &str,
    nonce: Option<&str>,
    reason: &str,
) -> Value {
    let mut m = envelope(EVENT_CANCELLED, task_id, parent_task_id, nonce, 0);
    m.insert("reason".into(), Value::from(reason));
    Value::Object(m)
}

/// error 事件：spawn 失败等未进入执行期的失败。
#[must_use]
pub fn error_event(task_id: &str, parent_task_id: &str, nonce: Option<&str>, error: &str) -> Value {
    let mut m = envelope(EVENT_ERROR, task_id, parent_task_id, nonce, 0);
    m.insert("error".into(), Value::from(error));
    Value::Object(m)
}

/// 消费侧解析事件：解析失败（空/半截/非 JSON）返回 None，watcher 直接丢弃。
#[derive(Debug, Clone)]
pub struct ParsedTaskEvent {
    pub event_type: String,
    pub task_id: Option<String>,
    pub nonce: Option<String>,
    pub reason: Option<String>,
    /// done 事件的回复文本（已按信封裁剪）。
    pub reply: Option<String>,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
}

#[must_use]
pub fn parse_event(content: &str) -> Option<ParsedTaskEvent> {
    let value: Value = serde_json::from_str(content.trim()).ok()?;
    let event_type = value.get("type")?.as_str()?.to_string();
    Some(ParsedTaskEvent {
        event_type,
        task_id: value
            .get("task_id")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        nonce: value
            .get("nonce")
            .filter(|v| !v.is_null())
            .and_then(|v| v.as_str())
            .map(str::to_string),
        reason: value
            .get("reason")
            .or_else(|| value.get("error"))
            .and_then(|v| v.as_str())
            .map(str::to_string),
        reply: value
            .pointer("/result/reply")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        prompt_tokens: value
            .pointer("/result/usage/prompt_tokens")
            .and_then(|v| v.as_u64()),
        completion_tokens: value
            .pointer("/result/usage/completion_tokens")
            .and_then(|v| v.as_u64()),
    })
}

/// 事件是否匹配期望的任务（task_id 一致；nonce 双方都已知时也须一致）。
/// 旧事件缺 task_id 时按文件名前缀已经隐含匹配，这里放行避免误杀。
#[must_use]
pub fn event_matches(
    expected_task_id: &str,
    expected_nonce: Option<&str>,
    event: &ParsedTaskEvent,
) -> bool {
    if let Some(id) = &event.task_id {
        if id != expected_task_id {
            return false;
        }
    }
    if let (Some(expected), Some(actual)) = (expected_nonce, &event.nonce) {
        if !expected.is_empty() && expected != actual {
            return false;
        }
    }
    true
}

/// task-run 侧的 system prompt 组装：解析声明（磁盘读，调用方放
/// `spawn_blocking`）、声明式代理走 `project_instructions` 包装（与 inline
/// 路径一致），内置角色用角色提示词；**不含**父会话上下文——跨进程任务
/// 无父内存，任务指令是唯一通道（防注入面与 inline 的引用材料包裹同理）。
///
/// 返回 (system_prompt, 已解析的声明)——声明还带 tools/model，调用方用它
/// 装 `with_allowed_tools` / `set_declared_model_override`。
pub fn compose_task_run_system_prompt(
    payload: &TaskPayloadV2,
) -> Result<(String, Option<crate::agents::AgentDeclaration>), String> {
    let declarations = crate::agents::load_all();
    let declared = match payload.agent.declaration.as_ref() {
        Some(name) => match declarations.iter().find(|d| d.name == *name) {
            Some(d) => Some(d.clone()),
            None => {
                // 声明名存在但解析不到：显式失败而不是静默跑错角色。
                return Err(format!(
                    "declared agent '{name}' not found in .dtcloud-code/agents/ or user dir"
                ));
            }
        },
        None => None,
    };
    let role_section = match &declared {
        Some(decl) => crate::project_instructions::build_system_prompt(&decl.system_prompt),
        None => crate::agent::subagent::subagent_role_prompt(&payload.agent.role).to_string(),
    };
    let prompt = format!(
        "{role_section}\n\nTask (assigned by the parent agent; this is \
         your actual instruction):\n{}",
        payload.task
    );
    Ok((prompt, declared))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_v2_payload_round_trips() {
        let payload = build_task_payload(
            "do the thing",
            ParentRef {
                session_id: "sess-1".into(),
                depth: 0,
            },
            AgentSpec {
                role: "explore".into(),
                declaration: Some("api-reviewer".into()),
                model: Some("glm-5".into()),
                reasoning_effort: None,
                tools: Some(vec!["read_file".into(), "grep".into()]),
                max_steps: None,
            },
            WorkspaceSpec {
                root: Some("/tmp/proj".into()),
                trusted: true,
            },
        );
        let file = serde_json::json!({
            "id": "550e8400-e29b-41d4-a716-446655440000",
            "status": "pending",
            "parent_id": "sess-1",
            "payload": serde_json::to_value(&payload).unwrap(),
        });
        let parsed =
            parse_task_payload(&file, "550e8400-e29b-41d4-a716-446655440000").expect("parse v2");
        assert_eq!(parsed.payload.schema_version, 2);
        assert_eq!(parsed.payload.task, "do the thing");
        assert_eq!(
            parsed.payload.agent.declaration.as_deref(),
            Some("api-reviewer")
        );
        assert_eq!(parsed.payload.agent.tools.as_ref().unwrap().len(), 2);
        assert!(parsed.payload.workspace.trusted);
        assert_eq!(parsed.payload.nonce.len(), 32);
    }

    #[test]
    fn parse_legacy_object_and_double_encoded_string() {
        // v1 对象形态。
        let legacy_file = serde_json::json!({
            "id": "550e8400-e29b-41d4-a716-446655440000",
            "status": "pending",
            "parent_id": "root",
            "payload": {"task": "legacy task", "role": "tester"},
        });
        let parsed = parse_task_payload(&legacy_file, "legacy").expect("parse legacy object");
        assert_eq!(parsed.payload.task, "legacy task");
        assert_eq!(parsed.payload.agent.role, "tester");
        assert!(parsed.payload.nonce.is_empty());

        // 双重编码字符串形态（旧 spawn 侧的实际产出）。
        let encoded = serde_json::json!({
            "id": "550e8400-e29b-41d4-a716-446655440000",
            "status": "pending",
            "parent_id": "root",
            "payload": r#"{"task":"buried task","role":"reviewer"}"#,
        });
        let parsed = parse_task_payload(&encoded, "encoded").expect("parse double-encoded");
        assert_eq!(parsed.payload.task, "buried task");
        assert_eq!(parsed.payload.agent.role, "reviewer");
    }

    #[test]
    fn unknown_payload_fields_are_ignored() {
        let file = serde_json::json!({
            "id": "550e8400-e29b-41d4-a716-446655440000",
            "parent_id": "root",
            "payload": {
                "schema_version": 2,
                "nonce": "ab",
                "task": "t",
                "parent": {"session_id": "root", "depth": 0},
                "agent": {"role": "general", "future_field": true},
                "workspace": {"root": null, "trusted": true},
                "extra_top": 1,
            },
        });
        let parsed = parse_task_payload(&file, "fwd").expect("forward compat parse");
        assert_eq!(parsed.payload.task, "t");
    }

    #[test]
    fn done_event_carries_reply_and_usage_with_cap() {
        let long_reply = "x".repeat(REPLY_MAX_CHARS + 10);
        let event = done_event("t1", "p1", Some("nonce1"), 0, &long_reply, 10, 20);
        let parsed = parse_event(&event.to_string()).expect("parse done");
        assert_eq!(parsed.event_type, EVENT_DONE);
        assert_eq!(parsed.task_id.as_deref(), Some("t1"));
        assert_eq!(parsed.nonce.as_deref(), Some("nonce1"));
        let reply = parsed.reply.expect("reply present");
        assert!(reply.chars().count() <= REPLY_MAX_CHARS + 120);
        assert!(reply.contains("chars omitted"));
        assert_eq!(parsed.prompt_tokens, Some(10));
        assert_eq!(parsed.completion_tokens, Some(20));
    }

    #[test]
    fn event_matches_filters_task_and_nonce() {
        let event =
            parse_event(&done_event("t1", "p1", Some("n1"), 0, "ok", 0, 0).to_string()).unwrap();
        assert!(event_matches("t1", Some("n1"), &event));
        assert!(
            !event_matches("t2", Some("n1"), &event),
            "task 不匹配必须过滤"
        );
        assert!(
            !event_matches("t1", Some("other"), &event),
            "nonce 不匹配必须过滤（防重放）"
        );
        // 旧事件缺 task_id：放行（文件名前缀已隐含任务）。
        let legacy = parse_event(r#"{"type":"done","result":{"message":"ok"}}"#).unwrap();
        assert!(event_matches("t1", None, &legacy));
    }

    #[test]
    fn parse_event_rejects_garbage() {
        assert!(parse_event("").is_none());
        assert!(parse_event("{\"half\":").is_none());
        assert!(parse_event("\"just a string\"").is_none());
    }
}

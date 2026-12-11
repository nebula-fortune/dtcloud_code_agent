//! `dtcode acp`：Agent Client Protocol（ACP）服务端出口（batch14 RFC S1 骨架）。
//!
//! 宿主（Orca / Zed / JetBrains / Neovim、Emacs）以 **NDJSON 的 JSON-RPC 2.0**
//! 驱动本进程：`initialize` → `session/new` → `session/prompt`；turn 期间以
//! `session/update` 通知回流文本增量，turn 结束回 `{ "stopReason": ... }`。
//!
//! 协议形状取自 dsh 的 acp profile 实测（2026-12-11，NDJSON 分帧、
//! `protocolVersion: 1`、`session/new` 回 `sessionId` + `configOptions`），
//! 与 [batch14 RFC](../../../docs/plans/batch14_rfc_acp_server.md) §2 一致。
//!
//! 语义细节对照了本机安装的 `@deepseek-ai/dsh-acp`（MIT）与官方
//! `@agentclientprotocol/sdk` 的源码：能力位字段名、`stopReason` 取值、
//! 权限选项 kind、`usage` 形状，以及"turn 失败走 JSON-RPC error 而不是
//! stopReason"这条，都按它的实现对齐。
//!
//! 纪律（与 `mcp serve` 同源）：
//! - stdout 只走协议，日志一律 stderr；
//! - 最小装配：不连 daemon、不隐式拉起，provider/registry 只建一次；
//! - **不做 `--yolo`**：ACP 模式下宿主是用户界面，权限门必须保持可拒绝
//!   （RFC D5）。S1 还没有 `session/request_permission`，因此写工具实际是
//!   fail-closed 拒绝——S3 补上往返后才会出现"宿主弹窗批准"。
//!
//! S1 覆盖面：三个方法 + 文本/思考增量。工具卡片（S2）、权限（S3）、
//! 取消与模型选择（S4）留给后续切片。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use dtcloud_code_core::agent::{Agent, AgentConfig, StreamEvent};
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

mod updates;

/// 对齐的 ACP 协议版本（dsh acp 实测返回 1）。
const PROTOCOL_VERSION: u64 = 1;

/// `initialize` 回报的 agent 名。
const AGENT_NAME: &str = "dtcode";

/// 进程级装配：provider / registry / config 只建一次，会话各自建 Agent。
struct AcpDeps {
    provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    registry: Arc<dtcloud_code_core::tool::Registry>,
    config: dtcloud_code_config::Config,
    system_prompt: String,
    max_steps: u32,
    cwd: PathBuf,
    /// 只允许不弱于默认的沙箱/审批设置（见 `serve` 的守卫）。
    sandbox_mode: dtcloud_code_permission::SandboxMode,
    approval_policy: dtcloud_code_permission::ApprovalPolicy,
}

/// JSON-RPC 错误（只用于请求级失败，不用于 turn 失败——后者走 stopReason）。
struct RpcError {
    code: i64,
    message: String,
}

impl RpcError {
    fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    /// 参数不合法（sessionId 缺失、prompt 无文本块、会话不存在）。
    fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(-32602, message)
    }
}

/// 入口：`dtcode acp`。
pub async fn serve(
    model_override: Option<&str>,
    max_steps: Option<u32>,
    yolo: bool,
    sandbox: Option<dtcloud_code_permission::SandboxMode>,
    approval: Option<dtcloud_code_permission::ApprovalPolicy>,
) -> anyhow::Result<()> {
    // RFC batch14 D5：ACP 模式下宿主是用户界面，权限门必须保持"可拒绝"。
    // 全局旗标在 clap 层对所有子命令可见，这里显式拒绝弱化安全面的组合。
    if yolo
        || sandbox == Some(dtcloud_code_permission::SandboxMode::DangerFullAccess)
        || approval == Some(dtcloud_code_permission::ApprovalPolicy::Never)
    {
        anyhow::bail!(
            "dtcode acp 不接受 --yolo / --sandbox danger-full-access / \
             --ask-for-approval never：ACP 由外部宿主驱动，权限门必须保持可拒绝\
             （batch14 RFC D5）。需要无人值守请改用 `dtcode run`。"
        );
    }
    let config = super::provider_setup::ensure_providers_or_guide(model_override)?;
    let setup = super::provider_setup::setup_provider_and_registry(&config, None).await?;
    let system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &super::default_system_prompt(),
    );
    let deps = AcpDeps {
        provider: setup.provider,
        registry: setup.registry,
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        system_prompt,
        sandbox_mode: sandbox.unwrap_or_default(),
        approval_policy: approval.unwrap_or_default(),
        config,
    };
    eprintln!(
        "[acp] dtcode acp 就绪：stdio（NDJSON JSON-RPC 2.0，协议版本 {PROTOCOL_VERSION}）；\
         日志走 stderr；会话工作目录 {}",
        deps.cwd.display()
    );
    let reader = tokio::io::BufReader::new(tokio::io::stdin());
    let mut writer = tokio::io::stdout();
    run_loop(reader, &mut writer, deps).await
}

/// 主循环：读一行 / 分发 / 写回。泛型化是为了单测能用内存管道驱动。
async fn run_loop<R, W>(mut reader: R, writer: &mut W, deps: AcpDeps) -> anyhow::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut sessions: HashMap<String, Agent> = HashMap::new();
    let mut turn_seq: u64 = 0;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(trimmed) {
            Ok(value) => value,
            Err(e) => {
                write_message(
                    writer,
                    &error_response(Value::Null, -32700, format!("parse error: {e}")),
                )
                .await?;
                continue;
            }
        };
        if let Some(response) =
            handle_message(&mut sessions, &deps, writer, &mut turn_seq, &message).await
        {
            write_message(writer, &response).await?;
        }
    }
    Ok(())
}

/// 分发一条已解析的 JSON-RPC 消息；返回 `None` 表示无需回包（通知，或宿主
/// 发来的响应——S1 不消费宿主响应）。
async fn handle_message<W>(
    sessions: &mut HashMap<String, Agent>,
    deps: &AcpDeps,
    writer: &mut W,
    turn_seq: &mut u64,
    message: &Value,
) -> Option<Value>
where
    W: AsyncWrite + Unpin,
{
    let method = message.get("method").and_then(Value::as_str)?;
    let id = message.get("id").cloned()?;
    let params = message.get("params").cloned().unwrap_or(Value::Null);

    let result = match method {
        "initialize" => Ok(initialize_result()),
        "session/new" => create_session(sessions, deps, &params),
        "session/prompt" => run_prompt(sessions, writer, turn_seq, &params).await,
        other => Err(RpcError::new(-32601, format!("method not found: {other}"))),
    };
    Some(match result {
        Ok(value) => ok_response(id, value),
        Err(e) => error_response(id, e.code, e.message),
    })
}

/// `initialize`：版本协商 + 能力声明。能力照本切片真实支持面声明，
/// 不虚报（宿主会据此决定发什么）。
fn initialize_result() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "agentInfo": { "name": AGENT_NAME, "version": env!("CARGO_PKG_VERSION") },
        "agentCapabilities": {
            // S4 才做 load/resume：false 是显式声明，不留给宿主猜默认值。
            "loadSession": false,
            "promptCapabilities": {
                "image": false,
                "audio": false,
                "embeddedContext": false
            },
            "mcpCapabilities": { "http": false, "sse": false, "acp": false },
            // 空对象 = 一个会话级能力都不支持（list/resume/close 是 S4）。
            "sessionCapabilities": {}
        },
        "authMethods": []
    })
}

/// `session/new`：建 dtcode 会话 + Agent，返回 host 侧 sessionId。
fn create_session(
    sessions: &mut HashMap<String, Agent>,
    deps: &AcpDeps,
    params: &Value,
) -> Result<Value, RpcError> {
    // 宿主传的 cwd 在 S1 不切换：cwd 是进程级全局状态，多会话下切换会互相
    // 踩踏。进程 cwd 由宿主启动我们时决定（Orca/Zed 都在工作区里拉起）。
    if let Some(cwd) = params.get("cwd").and_then(Value::as_str) {
        let requested = PathBuf::from(cwd);
        if requested != deps.cwd {
            eprintln!(
                "[acp] session/new 收到 cwd={}，与进程 cwd={} 不同；S1 不切换（见 RFC D3）",
                requested.display(),
                deps.cwd.display()
            );
        }
    }

    let session_id = dtcloud_code_core::session_store::new_session_id();
    let agent_config = AgentConfig {
        max_steps: deps.max_steps,
        system_prompt: deps.system_prompt.clone(),
        session_id: session_id.clone(),
        ..AgentConfig::default()
    };
    // 与 serve/feishu 共用装配入口：gate / 沙箱 / 可选件同源。YOLO 恒关。
    let mut assembly = super::AgentAssembly::new(&deps.config);
    assembly.sandbox_mode = deps.sandbox_mode;
    assembly.approval_policy = deps.approval_policy;
    let agent = super::assemble_agent(
        deps.provider.clone(),
        deps.registry.clone(),
        agent_config,
        assembly,
    );
    sessions.insert(session_id.clone(), agent);
    Ok(json!({
        "sessionId": session_id,
        // S4 用 provider 配置填 model / thought_level 两个 select；
        // S1 给空数组，宿主会用它自己的默认值。
        "configOptions": []
    }))
}

/// `session/prompt`：跑一个 turn，期间把 StreamEvent 转成 `session/update`。
async fn run_prompt<W>(
    sessions: &mut HashMap<String, Agent>,
    writer: &mut W,
    turn_seq: &mut u64,
    params: &Value,
) -> Result<Value, RpcError>
where
    W: AsyncWrite + Unpin,
{
    let session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::invalid_params("missing sessionId"))?
        .to_string();
    let text = extract_prompt_text(params.get("prompt"))
        .ok_or_else(|| RpcError::invalid_params("prompt must contain at least one text block"))?;

    let agent = sessions
        .get_mut(&session_id)
        .ok_or_else(|| RpcError::invalid_params(format!("unknown session: {session_id}")))?;

    *turn_seq += 1;
    let message_id = format!("turn-{turn_seq}");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    agent.swap_chunk_sender(Some(tx));

    // run 与转发并发：run 结束即释放发送端，接收端随之关闭。
    let run_and_release = async {
        let outcome = agent.run(&text).await;
        let _ = agent.swap_chunk_sender(None);
        outcome
    };
    let forward = forward_updates(&mut rx, writer, &session_id, &message_id);
    let (outcome, summary) = tokio::join!(run_and_release, forward);

    match outcome {
        Ok(()) => {
            let mut result = json!({ "stopReason": "end_turn" });
            if let Some(summary) = &summary {
                result["usage"] = usage_json(summary);
            }
            Ok(result)
        }
        Err(dtcloud_code_core::error::CoreError::Cancelled) => {
            Ok(json!({ "stopReason": "cancelled" }))
        }
        // 参考 dsh-acp：turn 真的失败时用 JSON-RPC error 报出去，而不是伪装成
        // 某个 stopReason——宿主据此展示真实原因，而不是把失败当正常收尾。
        Err(e) => Err(RpcError::new(-32603, format!("turn failed: {e}"))),
    }
}

/// 事件 → `session/update`。S1 只转文本与思考增量；工具卡片是 S2。
async fn forward_updates<W>(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<StreamEvent>,
    writer: &mut W,
    session_id: &str,
    message_id: &str,
) -> Option<dtcloud_code_core::agent::TurnSummary>
where
    W: AsyncWrite + Unpin,
{
    let mut projector = updates::UpdateProjector::new(message_id);
    let mut summary = None;
    // 内容不满阈值时靠 ticker 兜底冲出，避免长尾一段字卡到 turn 结束才出现。
    let mut ticker = tokio::time::interval(updates::FLUSH_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker.tick().await; // interval 的第一次 tick 立即可用，先消费掉

    loop {
        tokio::select! {
            // biased：事件优先于 ticker，保证同一批事件的顺序不被定时器插队。
            biased;
            incoming = rx.recv() => {
                let Some(event) = incoming else { break };
                let out = match event {
                    StreamEvent::TextDelta(text) => {
                        projector.push(updates::ChunkKind::Message, &text)
                    }
                    StreamEvent::ReasoningDelta(text) => {
                        projector.push(updates::ChunkKind::Thought, &text)
                    }
                    StreamEvent::ToolCall { name, id, arguments } => {
                        let mut batch = projector.flush();
                        batch.push(updates::tool_call_update(&name, &id, &arguments));
                        batch
                    }
                    StreamEvent::ToolResult { name, id, result, success } => {
                        let mut batch = projector.flush();
                        batch.push(updates::tool_result_update(&name, &id, &result, success));
                        batch
                    }
                    // TurnSummary 不单独发通知，作为 prompt 响应的 usage 回给宿主
                    // （ACP 的 usage 需要 totalTokens/inputTokens/outputTokens 三个必填数）。
                    StreamEvent::TurnSummary(turn) => {
                        summary = Some(turn);
                        continue;
                    }
                    StreamEvent::Done => {
                        let _ = emit_updates(writer, session_id, projector.flush()).await;
                        break;
                    }
                    _ => continue,
                };
                if !emit_updates(writer, session_id, out).await {
                    break;
                }
            }
            _ = ticker.tick(), if projector.has_pending() => {
                if !emit_updates(writer, session_id, projector.flush()).await {
                    break;
                }
            }
        }
    }
    // 通道关闭时可能还有积压（例如取消路径没有 Done）：补冲一次。
    let _ = emit_updates(writer, session_id, projector.flush()).await;
    summary
}

/// 写一批 update；返回 false 表示传输已断（调用方应停止继续读事件）。
async fn emit_updates<W>(writer: &mut W, session_id: &str, updates: Vec<Value>) -> bool
where
    W: AsyncWrite + Unpin,
{
    for update in updates {
        let note = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": session_id, "update": update }
        });
        if write_message(writer, &note).await.is_err() {
            return false;
        }
    }
    true
}

/// turn 聚合 → ACP `usage`（三个必填计数；缓存/思考 token 该版本非必需，先不填）。
fn usage_json(summary: &dtcloud_code_core::agent::TurnSummary) -> Value {
    json!({
        "totalTokens": summary.prompt_tokens + summary.completion_tokens,
        "inputTokens": summary.prompt_tokens,
        "outputTokens": summary.completion_tokens
    })
}

/// 取 prompt 里所有 text 块，按行拼接；没有文本内容返回 None。
fn extract_prompt_text(prompt: Option<&Value>) -> Option<String> {
    let blocks = prompt?.as_array()?;
    let joined = blocks
        .iter()
        .filter_map(|block| {
            (block.get("type").and_then(Value::as_str) == Some("text"))
                .then(|| block.get("text").and_then(Value::as_str))
                .flatten()
        })
        .collect::<Vec<_>>()
        .join("\n");
    (!joined.trim().is_empty()).then_some(joined)
}

fn ok_response(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error_response(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message.into() }
    })
}

async fn write_message<W>(writer: &mut W, value: &Value) -> std::io::Result<()>
where
    W: AsyncWrite + Unpin,
{
    let mut text =
        serde_json::to_string(value).map_err(|e| std::io::Error::other(format!("encode: {e}")))?;
    text.push('\n');
    writer.write_all(text.as_bytes()).await?;
    writer.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_core::provider::{Provider, ProviderConfig};
    use std::time::Duration;
    use tokio::io::BufReader;
    use tokio::time::timeout;

    fn echo_provider() -> Arc<dyn Provider> {
        Arc::new(dtcloud_code_provider_echo::EchoProvider::from_config(
            ProviderConfig {
                name: "echo-acp-test".into(),
                kind: "echo".into(),
                base_url: String::new(),
                model: "echo-model".into(),
                api_key: String::new(),
                api_key_env: String::new(),
                extra: Default::default(),
                model_alias: None,
                compat: None,
            },
        ))
    }

    fn test_deps() -> AcpDeps {
        AcpDeps {
            provider: echo_provider(),
            registry: Arc::new(dtcloud_code_core::tool::Registry::new()),
            config: dtcloud_code_config::Config::default(),
            system_prompt: String::new(),
            max_steps: 4,
            cwd: PathBuf::from("."),
            sandbox_mode: dtcloud_code_permission::SandboxMode::default(),
            approval_policy: dtcloud_code_permission::ApprovalPolicy::default(),
        }
    }

    async fn send_line<W: AsyncWrite + Unpin>(writer: &mut W, value: Value) {
        write_message(writer, &value).await.expect("write");
    }

    async fn next_json<R: AsyncBufRead + Unpin>(lines: &mut tokio::io::Lines<R>) -> Value {
        let line = timeout(Duration::from_secs(20), lines.next_line())
            .await
            .expect("host read timed out")
            .expect("io")
            .expect("stream closed");
        serde_json::from_str(&line).expect("json")
    }

    /// 端到端：走真实主循环 + 真实 Agent（echo provider），覆盖
    /// initialize → session/new → session/prompt 的完整往返与文本增量。
    #[tokio::test]
    async fn initialize_new_prompt_roundtrip_streams_text() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (server_read, mut server_write) = tokio::io::split(server);
        let deps = test_deps();
        let server_task = tokio::spawn(async move {
            run_loop(BufReader::new(server_read), &mut server_write, deps).await
        });

        let (client_read, mut client_write) = tokio::io::split(client);
        let mut lines = BufReader::new(client_read).lines();

        // 1) initialize
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion": 1,
                "clientCapabilities": {},
                "clientInfo": {"name":"mock-host","version":"0"}
            }}),
        )
        .await;
        let init = next_json(&mut lines).await;
        assert_eq!(init["id"], 1);
        assert_eq!(init["result"]["protocolVersion"], PROTOCOL_VERSION);
        assert_eq!(init["result"]["agentInfo"]["name"], AGENT_NAME);
        assert_eq!(
            init["result"]["agentCapabilities"]["promptCapabilities"]["image"],
            false
        );

        // 2) session/new
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":".","mcpServers":[]}}),
        )
        .await;
        let created = next_json(&mut lines).await;
        let session_id = created["result"]["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string();
        assert!(!session_id.is_empty());

        // 3) session/prompt：先收 session/update 通知，再收响应
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{
                "sessionId": session_id,
                "prompt": [{"type":"text","text":"hello acp"}]
            }}),
        )
        .await;

        let mut text = String::new();
        let stop_reason = loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update") {
                let update = &msg["params"]["update"];
                assert_eq!(msg["params"]["sessionId"], session_id);
                if update["sessionUpdate"] == "agent_message_chunk" {
                    text.push_str(update["content"]["text"].as_str().unwrap_or_default());
                }
                continue;
            }
            assert_eq!(msg["id"], 3, "unexpected message: {msg}");
            break msg["result"]["stopReason"]
                .as_str()
                .unwrap_or_default()
                .to_string();
        };

        assert_eq!(stop_reason, "end_turn");
        assert_eq!(text, "echo: hello acp");

        // duplex 要两边都释放，服务端才会读到 EOF 退出。
        drop(client_write);
        drop(lines);
        timeout(Duration::from_secs(10), server_task)
            .await
            .expect("server did not exit on stdin close")
            .expect("join")
            .expect("loop");
    }

    /// 未知方法 / 通知 / 非法参数的错误语义。
    #[tokio::test]
    async fn protocol_errors_are_reported_per_request() {
        let (client, server) = tokio::io::duplex(8 * 1024);
        let (server_read, mut server_write) = tokio::io::split(server);
        let deps = test_deps();
        let server_task = tokio::spawn(async move {
            run_loop(BufReader::new(server_read), &mut server_write, deps).await
        });
        let (client_read, mut client_write) = tokio::io::split(client);
        let mut lines = BufReader::new(client_read).lines();

        // 未知方法 → -32601
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":7,"method":"session/fork","params":{}}),
        )
        .await;
        let err = next_json(&mut lines).await;
        assert_eq!(err["error"]["code"], -32601);

        // 未知会话 → -32602
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":8,"method":"session/prompt","params":{
                "sessionId": "nope", "prompt": [{"type":"text","text":"hi"}]
            }}),
        )
        .await;
        let err = next_json(&mut lines).await;
        assert_eq!(err["error"]["code"], -32602);

        // 通知（无 id）不回包：紧接着的合法请求应当拿到 id=9 的响应
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"nope"}}),
        )
        .await;
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":9,"method":"initialize","params":{}}),
        )
        .await;
        let ok = next_json(&mut lines).await;
        assert_eq!(ok["id"], 9);
        assert_eq!(ok["result"]["protocolVersion"], PROTOCOL_VERSION);

        drop(client_write);
        drop(lines);
        let _ = timeout(Duration::from_secs(10), server_task).await;
    }

    /// 转发级端到端：文本先出、工具卡片按 tool_call → tool_call_update 顺序，
    /// 且工具事件前会把积压文本冲出去（否则宿主先看到卡片、后看到上下文）。
    #[tokio::test]
    async fn forward_updates_orders_text_before_tool_cards() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        tx.send(StreamEvent::TextDelta("checking".into()))
            .expect("send text");
        tx.send(StreamEvent::ToolCall {
            name: "read_file".into(),
            id: "call-1".into(),
            arguments: "{\"path\":\"a.txt\"}".into(),
        })
        .expect("send tool_call");
        tx.send(StreamEvent::ToolResult {
            name: "read_file".into(),
            id: "call-1".into(),
            result: "file body".into(),
            success: true,
        })
        .expect("send tool_result");
        tx.send(StreamEvent::Done).expect("send done");
        drop(tx);

        let mut sink: Vec<u8> = Vec::new();
        let summary = forward_updates(&mut rx, &mut sink, "sess-1", "turn-1").await;
        assert!(summary.is_none(), "没有 TurnSummary 时返回 None");

        let text = String::from_utf8(sink).expect("utf8");
        let updates: Vec<Value> = text
            .lines()
            .map(|line| {
                let msg: Value = serde_json::from_str(line).expect("json");
                assert_eq!(msg["method"], "session/update");
                assert_eq!(msg["params"]["sessionId"], "sess-1");
                msg["params"]["update"].clone()
            })
            .collect();

        assert_eq!(
            updates.len(),
            3,
            "文本 + tool_call + tool_call_update: {updates:?}"
        );
        assert_eq!(updates[0]["sessionUpdate"], "agent_message_chunk");
        assert_eq!(updates[0]["content"]["text"], "checking");
        assert_eq!(updates[1]["sessionUpdate"], "tool_call");
        assert_eq!(updates[1]["toolCallId"], "call-1");
        assert_eq!(updates[1]["kind"], "read");
        assert_eq!(updates[2]["sessionUpdate"], "tool_call_update");
        assert_eq!(updates[2]["status"], "completed");
    }

    #[test]
    fn prompt_text_joins_blocks_and_ignores_non_text() {
        let prompt = json!([
            {"type":"text","text":"line one"},
            {"type":"image","data":"…"},
            {"type":"text","text":"line two"}
        ]);
        assert_eq!(
            extract_prompt_text(Some(&prompt)).as_deref(),
            Some("line one\nline two")
        );
        assert!(extract_prompt_text(Some(&json!([{"type":"image"}]))).is_none());
        assert!(extract_prompt_text(None).is_none());
    }

    #[test]
    fn initialize_declares_only_real_capabilities() {
        let init = initialize_result();
        assert_eq!(init["protocolVersion"], PROTOCOL_VERSION);
        assert_eq!(
            init["agentCapabilities"]["promptCapabilities"]["image"],
            false
        );
        assert_eq!(init["agentCapabilities"]["mcpCapabilities"]["http"], false);
        assert_eq!(init["authMethods"], json!([]));
    }
}

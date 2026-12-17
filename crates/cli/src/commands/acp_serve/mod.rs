//! `dtcode acp`：Agent Client Protocol（ACP）服务端出口。
//!
//! 宿主（Orca / Zed / JetBrains / Neovim、Emacs）以 **NDJSON 的 JSON-RPC 2.0**
//! 驱动本进程：`initialize` → `session/new` → `session/prompt`；turn 期间以
//! `session/update` 通知回流文本/思考/工具卡片，并可反向发起
//! `session/request_permission` 请宿主裁决写操作。
//!
//! 协议形状取自 dsh 的 acp profile 实测与两处本机源码：`@deepseek-ai/dsh-acp`
//! （MIT，含 TypeScript 源码）与官方 `@agentclientprotocol/sdk` 的 zod schema。
//! 语义细节（`stopReason` 取值、turn 失败走 JSON-RPC error、`usage` 形状、
//! 权限选项 one-shot 模型）都按它们的实现对齐。
//!
//! 纪律（与 `mcp serve` 同源）：
//! - stdout 只走协议，日志一律 stderr；
//! - 最小装配：不连 daemon、不隐式拉起，provider/registry 只建一次；
//! - **不做 `--yolo`**：ACP 模式下宿主是用户界面，权限门必须保持可拒绝
//!   （RFC D5）。
//!
//! 切片进度：S1 骨架（initialize/session/new/prompt + 文本流）、S2 工具卡片与
//! 流式合并、S3 权限往返（本文件 + `approver.rs`）。取消/模型选择是 S4。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use dtcloud_code_core::agent::{Agent, AgentConfig, StreamEvent};
use dtcloud_code_permission::Approval;
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

mod approver;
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

/// 一次连接的服务状态：会话表 + 传输 + 权限通道。
///
/// 做成结构体而不是一串自由函数，是因为 turn 进行中要同时读宿主响应、
/// 转发 update、处理权限请求——都需要对 reader/writer/asks 的可写访问，
/// 拆字段借用比传一长串 `&mut` 清楚。
struct Server<'a, R, W> {
    reader: R,
    writer: &'a mut W,
    deps: AcpDeps,
    sessions: HashMap<String, Agent>,
    broker: approver::PermissionBroker,
    asks: mpsc::UnboundedReceiver<approver::PermissionAsk>,
    /// turn 序号，拼进 `messageId`。
    turn_seq: u64,
    /// agent → client 请求的 id 分配器（权限请求用）。
    request_ids: u64,
}

impl<R, W> Server<'_, R, W>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    async fn run(mut self) -> anyhow::Result<()> {
        let mut line = String::new();
        loop {
            line.clear();
            if self.reader.read_line(&mut line).await? == 0 {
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
                        self.writer,
                        &error_response(Value::Null, -32700, format!("parse error: {e}")),
                    )
                    .await?;
                    continue;
                }
            };
            if let Some(response) = self.handle(&message).await {
                write_message(self.writer, &response).await?;
            }
        }
        Ok(())
    }

    /// 分发一条已解析的 JSON-RPC 消息；返回 `None` 表示无需回包（通知，或
    /// 宿主发来的响应——turn 之外的宿主响应直接丢弃）。
    async fn handle(&mut self, message: &Value) -> Option<Value> {
        let method = message.get("method").and_then(Value::as_str)?;
        let id = message.get("id").cloned()?;
        let params = message.get("params").cloned().unwrap_or(Value::Null);

        let result = match method {
            "initialize" => Ok(initialize_result()),
            "session/new" => self.create_session(&params),
            "session/prompt" => self.run_prompt(&params).await,
            other => Err(RpcError::new(-32601, format!("method not found: {other}"))),
        };
        Some(match result {
            Ok(value) => ok_response(id, value),
            Err(e) => error_response(id, e.code, e.message),
        })
    }

    /// `session/new`：建 dtcode 会话 + Agent，返回 host 侧 sessionId。
    fn create_session(&mut self, params: &Value) -> Result<Value, RpcError> {
        // 宿主传的 cwd 目前不切换：cwd 是进程级全局状态，多会话下切换会互相
        // 踩踏。进程 cwd 由宿主启动我们时决定（Orca/Zed 都在工作区里拉起）。
        if let Some(cwd) = params.get("cwd").and_then(Value::as_str) {
            let requested = PathBuf::from(cwd);
            if requested != self.deps.cwd {
                eprintln!(
                    "[acp] session/new 收到 cwd={}，与进程 cwd={} 不同；暂不切换（见 RFC D3）",
                    requested.display(),
                    self.deps.cwd.display()
                );
            }
        }

        let session_id = dtcloud_code_core::session_store::new_session_id();
        let agent_config = AgentConfig {
            max_steps: self.deps.max_steps,
            system_prompt: self.deps.system_prompt.clone(),
            session_id: session_id.clone(),
            ..AgentConfig::default()
        };
        // 与 serve/feishu 共用装配入口；gate 换成 ACP 版（宿主裁决）。
        let mut assembly = super::AgentAssembly::new(&self.deps.config);
        assembly.sandbox_mode = self.deps.sandbox_mode;
        assembly.approval_policy = self.deps.approval_policy;
        assembly.gate_override = Some(Some(Arc::new(self.acp_gate())));
        let agent = super::assemble_agent(
            self.deps.provider.clone(),
            self.deps.registry.clone(),
            agent_config,
            assembly,
        );
        self.sessions.insert(session_id.clone(), agent);
        Ok(json!({
            "sessionId": session_id,
            // S4 用 provider 配置填 model / thought_level 两个 select；
            // 现在给空数组，宿主会用它自己的默认值。
            "configOptions": []
        }))
    }

    /// 与其它入口同源策略、但把 Ask 交给 ACP 宿主的权限门。
    fn acp_gate(&self) -> dtcloud_code_permission::Gate {
        let (mode, edit_mode, bash_mode) = dtcloud_code_permission::resolve_dual_modes(
            self.deps.approval_policy,
            &self.deps.config.permissions.edit_mode,
            &self.deps.config.permissions.command_mode,
        );
        let policy = dtcloud_code_permission::policy_from_config_dual(
            mode,
            edit_mode,
            bash_mode,
            &self.deps.config.permissions.deny,
            &self.deps.config.permissions.allow,
            &self.deps.config.permissions.ask,
        );
        dtcloud_code_permission::Gate::with_approver(
            policy,
            Some(Arc::new(approver::AcpApprover::new(self.broker.clone()))),
        )
    }

    /// `session/prompt`：跑一个 turn，期间同时处理事件、权限请求与宿主消息。
    async fn run_prompt(&mut self, params: &Value) -> Result<Value, RpcError> {
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::invalid_params("missing sessionId"))?
            .to_string();
        let text = extract_prompt_text(params.get("prompt")).ok_or_else(|| {
            RpcError::invalid_params("prompt must contain at least one text block")
        })?;

        self.turn_seq += 1;
        let message_id = format!("turn-{}", self.turn_seq);

        let agent = self
            .sessions
            .get_mut(&session_id)
            .ok_or_else(|| RpcError::invalid_params(format!("unknown session: {session_id}")))?;

        // 取消令牌要在把 agent 借给 turn future 之前取好：future 存活期间
        // 不能再借 `&agent`（`Agent::cancel_token` 要 &self）。
        let cancel = agent.cancel_token();
        let (tx, mut rx) = mpsc::unbounded_channel();
        agent.swap_chunk_sender(Some(tx));

        let mut projector = updates::UpdateProjector::new(message_id);
        let mut summary = None;
        let mut pending: HashMap<u64, tokio::sync::oneshot::Sender<Approval>> = HashMap::new();
        let mut line = String::new();
        // 宿主已关输入（EOF）：置位后禁用 select 的读分支。EOF 之后
        // read_line 恒立即返回 0，读分支继续留在 select 里会让循环空转
        // 忙等——turn 收敛慢时进程打满 CPU，单线程运行时下还会饿死其它
        // 任务，令 turn 永远无法收敛。
        let mut host_gone = false;
        let mut ticker = tokio::time::interval(updates::FLUSH_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await; // interval 的第一次 tick 立即可用，先消费掉

        let outcome = {
            let turn = agent.run(&text);
            tokio::pin!(turn);
            loop {
                tokio::select! {
                    // biased：事件/宿主消息优先于 ticker，避免定时器插队打乱顺序。
                    biased;
                    res = &mut turn => break res,
                    Some(event) = rx.recv() => {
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
                            // TurnSummary 不单独发通知，作为 prompt 响应的 usage 回给宿主。
                            StreamEvent::TurnSummary(ended) => {
                                summary = Some(ended);
                                continue;
                            }
                            StreamEvent::Done => {
                                let _ = emit_updates(&mut *self.writer, &session_id, projector.flush()).await;
                                continue;
                            }
                            _ => continue,
                        };
                        if !emit_updates(&mut *self.writer, &session_id, out).await {
                            // 传输断了：别再让模型继续烧 token。
                            cancel.cancel();
                        }
                    }
                    // 权限请求：先冲掉积压文本，宿主才看得到触发它的上下文。
                    Some(ask) = self.asks.recv() => {
                        let _ = emit_updates(&mut *self.writer, &session_id, projector.flush()).await;
                        self.request_ids += 1;
                        let request_id = self.request_ids;
                        let tool_call_id = format!("perm-{request_id}");
                        let request = json!({
                            "jsonrpc": "2.0",
                            "id": request_id,
                            "method": "session/request_permission",
                            "params": approver::permission_params(
                                &session_id,
                                &tool_call_id,
                                &ask.tool,
                                &ask.subject,
                                ask.read_only,
                            )
                        });
                        if write_message(&mut *self.writer, &request).await.is_err() {
                            let _ = ask.reply.send(Approval::Deny);
                        } else {
                            pending.insert(request_id, ask.reply);
                        }
                    }
                    // turn 期间的宿主消息：权限回包、取消、其它请求。
                    read = self.reader.read_line(&mut line), if !host_gone => {
                        if read.unwrap_or(0) == 0 {
                            // 宿主进程没了：取消 turn，等它收敛后返回；
                            // 此后不再读（见 host_gone 上的说明）。
                            host_gone = true;
                            cancel.cancel();
                            continue;
                        }
                        let raw = line.trim().to_string();
                        line.clear();
                        if raw.is_empty() {
                            continue;
                        }
                        // turn 期间不因宿主噪音中断：解析失败直接忽略。
                        if let Ok(message) = serde_json::from_str::<Value>(&raw) {
                                if message.get("method").is_none() {
                                    // 对我们请求的回包
                                    if let Some(id) = message.get("id").and_then(Value::as_u64) {
                                        if let Some(reply) = pending.remove(&id) {
                                            let decision = message
                                                .get("result")
                                                .map(approver::outcome_to_approval)
                                                .unwrap_or(Approval::Deny);
                                            let _ = reply.send(decision);
                                        }
                                    }
                                } else if message.get("method").and_then(Value::as_str)
                                    == Some("session/cancel")
                                {
                                    // 只取消与当前 turn 匹配的会话：多会话时，
                                    // 对其它/未知会话（或缺 sessionId）的取消
                                    // 不能误伤正在跑的 turn（ACP 的
                                    // session/cancel 是带 sessionId 的通知）。
                                    let target = message
                                        .get("params")
                                        .and_then(|p| p.get("sessionId"))
                                        .and_then(Value::as_str);
                                    if target == Some(session_id.as_str()) {
                                        cancel.cancel();
                                    }
                                } else if let Some(id) = message.get("id").cloned() {
                                    // 同一会话同一时刻只跑一个 turn（对齐 dsh）
                                    let response = error_response(
                                        id,
                                        -32600,
                                        "a prompt is already in flight for this session",
                                    );
                                    let _ = write_message(&mut *self.writer, &response).await;
                                }
                        }
                    }
                    _ = ticker.tick(), if projector.has_pending() => {
                        let _ = emit_updates(&mut *self.writer, &session_id, projector.flush()).await;
                    }
                }
            }
        };

        let _ = agent.swap_chunk_sender(None);
        let _ = emit_updates(&mut self.writer, &session_id, projector.flush()).await;
        // 未决权限请求（turn 已结束/宿主已断）：一律按拒绝收敛，不挂住 Approver。
        drop(pending);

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
}

/// 主循环入口；泛型化是为了单测能用内存管道驱动。
async fn run_loop<R, W>(reader: R, writer: &mut W, deps: AcpDeps) -> anyhow::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let (broker, asks) = approver::PermissionBroker::channel();
    Server {
        reader,
        writer,
        deps,
        sessions: HashMap::new(),
        broker,
        asks,
        turn_seq: 0,
        request_ids: 0,
    }
    .run()
    .await
}

/// `initialize`：版本协商 + 能力声明。能力照真实支持面声明，不虚报。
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

/// turn 聚合 → ACP `usage`（三个必填计数；缓存/思考 token 该版本非必需，先不填）。
fn usage_json(summary: &dtcloud_code_core::agent::TurnSummary) -> Value {
    json!({
        "totalTokens": summary.prompt_tokens + summary.completion_tokens,
        "inputTokens": summary.prompt_tokens,
        "outputTokens": summary.completion_tokens
    })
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

/// 写一批 update；返回 false 表示传输已断。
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

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use dtcloud_code_core::error::{CoreError, Result as CoreResult};
    use dtcloud_code_core::message::ToolCall as MessageToolCall;
    use dtcloud_code_core::provider::{Chunk, Provider, ProviderConfig, Request};
    use dtcloud_code_core::tool::{Registry, Tool};
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::io::AsyncRead;
    use tokio::io::BufReader;
    use tokio::time::timeout;
    use tokio_util::sync::CancellationToken;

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

    /// 首轮发一个写工具调用，次轮收尾——用来驱动权限往返。
    struct ToolCallingProvider {
        calls: AtomicUsize,
    }

    #[async_trait]
    impl Provider for ToolCallingProvider {
        fn name(&self) -> &str {
            "tool-script"
        }

        fn model(&self) -> &str {
            "tool-script-model"
        }

        async fn stream(
            &self,
            _request: Request,
            _cancel: CancellationToken,
        ) -> CoreResult<mpsc::Receiver<CoreResult<Chunk>>> {
            let round = self.calls.fetch_add(1, Ordering::SeqCst);
            let (tx, rx) = mpsc::channel(4);
            tokio::spawn(async move {
                if round == 0 {
                    let _ = tx
                        .send(Ok(Chunk::ToolCall(MessageToolCall {
                            id: "call-1".into(),
                            name: "write_x".into(),
                            arguments: "{}".into(),
                        })))
                        .await;
                } else {
                    let _ = tx.send(Ok(Chunk::TextDelta("done".into()))).await;
                    let _ = tx
                        .send(Ok(Chunk::Usage {
                            prompt_tokens: 1,
                            completion_tokens: 1,
                            cached_tokens: 0,
                        }))
                        .await;
                }
            });
            Ok(rx)
        }
    }

    struct WriteTool;

    #[async_trait]
    impl Tool for WriteTool {
        fn name(&self) -> &str {
            "write_x"
        }
        fn description(&self) -> &str {
            "写工具"
        }
        fn schema(&self) -> Value {
            json!({ "type": "object" })
        }
        async fn execute(&self, _args: Value) -> CoreResult<String> {
            Ok("wrote".into())
        }
    }

    /// stream() 先向测试回报「本任务已获得调度」，然后等取消令牌才放行：
    /// EOF 到达时 turn 稳定地停在 `provider.stream()` 内部——真实 provider
    /// 在这里做连接握手，取消令牌观察不到，收敛必须依赖其它任务获得调度。
    /// 这给「EOF 忙等」留出了真实的作恶窗口。
    struct HandoffProvider {
        /// gate 任务就绪后向测试回报（Clone，避免 stream(&self) 里搬 Option）。
        ack_tx: mpsc::UnboundedSender<()>,
    }

    #[async_trait]
    impl Provider for HandoffProvider {
        fn name(&self) -> &str {
            "handoff"
        }
        fn model(&self) -> &str {
            "handoff-model"
        }
        async fn stream(
            &self,
            _request: Request,
            cancel: CancellationToken,
        ) -> CoreResult<mpsc::Receiver<CoreResult<Chunk>>> {
            let (tx, rx) = mpsc::channel(4);
            let (gate_tx, gate_rx) = tokio::sync::oneshot::channel::<()>();
            let ack_tx = self.ack_tx.clone();
            tokio::spawn(async move {
                let _ = ack_tx.send(());
                cancel.cancelled().await;
                // 只放行流：不发 chunk、也不释放 tx——rx.recv() 保持
                // Pending，drain_stream 里就绪的只有 cancelled()，turn
                // 必然以 Cancelled 收敛，而不是被空通道的 None 提前
                // 收尾成 end_turn。
                let _ = gate_tx.send(());
                std::future::pending::<()>().await;
                drop(tx); // 不可达；仅为保活 tx，避免通道提前关闭
            });
            gate_rx.await.map_err(|_| {
                dtcloud_code_core::error::CoreError::ProviderError("handoff dropped".into())
            })?;
            Ok(rx)
        }
    }

    /// 发一段文本后停顿再收尾——给测试留出在 turn 进行中发送
    /// `session/cancel` 的时间窗。
    struct SlowEchoProvider;

    #[async_trait]
    impl Provider for SlowEchoProvider {
        fn name(&self) -> &str {
            "slow-echo"
        }
        fn model(&self) -> &str {
            "slow-echo-model"
        }
        async fn stream(
            &self,
            _request: Request,
            _cancel: CancellationToken,
        ) -> CoreResult<mpsc::Receiver<CoreResult<Chunk>>> {
            let (tx, rx) = mpsc::channel(4);
            tokio::spawn(async move {
                let _ = tx.send(Ok(Chunk::TextDelta("slow echo".into()))).await;
                tokio::time::sleep(Duration::from_millis(800)).await;
                let _ = tx
                    .send(Ok(Chunk::Usage {
                        prompt_tokens: 1,
                        completion_tokens: 1,
                        cached_tokens: 0,
                    }))
                    .await;
            });
            Ok(rx)
        }
    }

    /// 统计「已见 EOF」之后仍发起的读取次数：旧实现 EOF 后继续把读分支
    /// 留在 select 里忙等，每次空转都会打到这里；修复后 EOF 只读一次，
    /// 之后不再轮询读取。
    struct EofAwareReader<R> {
        inner: R,
        eof_seen: bool,
        reads_after_eof: Arc<AtomicUsize>,
    }

    impl<R> EofAwareReader<R> {
        fn new(inner: R, reads_after_eof: Arc<AtomicUsize>) -> Self {
            Self {
                inner,
                eof_seen: false,
                reads_after_eof,
            }
        }
    }

    impl<R: AsyncRead + Unpin> AsyncRead for EofAwareReader<R> {
        fn poll_read(
            self: Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            // 注意：BufReader 填缓冲走的是 poll_read（不经过 inner 的
            // poll_fill_buf），计数必须挂在这里。
            let this = self.get_mut();
            let before = buf.filled().len();
            let res = Pin::new(&mut this.inner).poll_read(cx, buf);
            if let std::task::Poll::Ready(Ok(())) = &res {
                if buf.filled().len() == before {
                    if this.eof_seen {
                        this.reads_after_eof.fetch_add(1, Ordering::SeqCst);
                    }
                    this.eof_seen = true;
                }
            }
            res
        }
    }

    impl<R: AsyncBufRead + Unpin> AsyncBufRead for EofAwareReader<R> {
        fn poll_fill_buf(
            self: Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<&[u8]>> {
            let this = self.get_mut();
            Pin::new(&mut this.inner).poll_fill_buf(cx)
        }

        fn consume(self: Pin<&mut Self>, amt: usize) {
            Pin::new(&mut self.get_mut().inner).consume(amt)
        }
    }

    fn test_deps() -> AcpDeps {
        AcpDeps {
            provider: echo_provider(),
            registry: Arc::new(Registry::new()),
            config: dtcloud_code_config::Config::default(),
            system_prompt: String::new(),
            max_steps: 4,
            cwd: PathBuf::from("."),
            sandbox_mode: dtcloud_code_permission::SandboxMode::default(),
            approval_policy: dtcloud_code_permission::ApprovalPolicy::default(),
        }
    }

    /// 带写工具的 deps：用于权限往返的端到端。
    fn tool_deps() -> AcpDeps {
        let mut registry = Registry::new();
        registry.register(Arc::new(WriteTool));
        AcpDeps {
            provider: Arc::new(ToolCallingProvider {
                calls: AtomicUsize::new(0),
            }),
            registry: Arc::new(registry),
            ..test_deps()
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

    /// S3 端到端：写工具触发 `session/request_permission`，宿主批准后工具执行，
    /// 卡片先 in_progress 后 completed；随后 turn 正常收尾。
    #[tokio::test]
    async fn write_tool_round_trips_permission_with_the_host() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (server_read, mut server_write) = tokio::io::split(server);
        let deps = tool_deps();
        let server_task = tokio::spawn(async move {
            run_loop(BufReader::new(server_read), &mut server_write, deps).await
        });
        let (client_read, mut client_write) = tokio::io::split(client);
        let mut lines = BufReader::new(client_read).lines();

        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":1,"method":"session/new","params":{"cwd":".","mcpServers":[]}}),
        )
        .await;
        let created = next_json(&mut lines).await;
        let session_id = created["result"]["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string();

        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{
                "sessionId": session_id,
                "prompt": [{"type":"text","text":"write it"}]
            }}),
        )
        .await;

        let mut saw_tool_call = false;
        let mut saw_completed = false;
        let mut saw_permission = false;
        let stop_reason = loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update") {
                let update = &msg["params"]["update"];
                match update["sessionUpdate"].as_str().unwrap_or_default() {
                    "tool_call" => {
                        saw_tool_call = true;
                        assert_eq!(update["toolCallId"], "call-1");
                    }
                    "tool_call_update" if update["status"] == "completed" => {
                        saw_completed = true;
                    }
                    _ => {}
                }
                continue;
            }
            if msg.get("method").and_then(Value::as_str) == Some("session/request_permission") {
                saw_permission = true;
                let params = &msg["params"];
                assert_eq!(params["sessionId"], session_id);
                let options = params["options"].as_array().expect("options");
                assert!(
                    options.iter().any(|o| o["kind"] == "allow_once")
                        && options.iter().all(|o| o["kind"] != "allow_always"),
                    "只发一次性选项: {options:?}"
                );
                // 宿主批准
                send_line(
                    &mut client_write,
                    json!({
                        "jsonrpc": "2.0",
                        "id": msg["id"],
                        "result": { "outcome": { "outcome": "selected", "optionId": "allow-once" } }
                    }),
                )
                .await;
                continue;
            }
            assert_eq!(msg["id"], 2, "unexpected message: {msg}");
            break msg["result"]["stopReason"]
                .as_str()
                .unwrap_or_default()
                .to_string();
        };

        assert!(saw_tool_call, "应收到 tool_call");
        assert!(saw_permission, "写工具必须向宿主请求权限");
        assert!(saw_completed, "批准后工具应执行完成");
        assert_eq!(stop_reason, "end_turn");

        drop(client_write);
        drop(lines);
        let _ = timeout(Duration::from_secs(10), server_task).await;
    }

    /// 回归：宿主在 turn 进行中关闭输入（EOF，半关写方向）。EOF 必须取消
    /// 当前 turn 并收敛；且服务端看到 EOF 后不得继续轮询读取——旧实现把
    /// 恒返回 0 的 read_line 继续留在 select 里，turn 收敛前循环一直空转
    /// 忙等（CPU 打满），用 EofAwareReader 把它变成可断言的读次数。
    #[tokio::test]
    async fn host_eof_mid_turn_cancels_turn_and_still_converges() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (server_read, mut server_write) = tokio::io::split(server);
        // ack：确认 turn 已停在 provider.stream() 里，EOF 只在这之后关。
        let (ack_tx, mut ack_rx) = mpsc::unbounded_channel();
        let reads_after_eof = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&reads_after_eof);
        let deps = AcpDeps {
            provider: Arc::new(HandoffProvider { ack_tx }),
            ..test_deps()
        };
        let server_task = tokio::spawn(async move {
            let reader = EofAwareReader::new(server_read, counter);
            run_loop(BufReader::new(reader), &mut server_write, deps).await
        });
        let mut lines = BufReader::new(client).lines();

        send_line(
            lines.get_mut(),
            json!({"jsonrpc":"2.0","id":1,"method":"session/new","params":{"cwd":".","mcpServers":[]}}),
        )
        .await;
        let created = next_json(&mut lines).await;
        let session_id = created["result"]["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string();

        send_line(
            lines.get_mut(),
            json!({"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{
                "sessionId": session_id,
                "prompt": [{"type":"text","text":"slow"}]
            }}),
        )
        .await;
        // 等 turn 真正停在 provider.stream() 的握手点（取消观察不到）。
        timeout(Duration::from_secs(5), ack_rx.recv())
            .await
            .expect("turn 未进入 provider.stream()：测试编排失败")
            .expect("ack channel");
        // turn 进行中关闭输入：半关写方向，服务端读到 EOF（读方向保持
        // 打开，还能收到服务端的收尾响应）。
        lines
            .get_mut()
            .shutdown()
            .await
            .expect("host half-close write side");

        // turn 应被取消并收敛，服务端回 stopReason=cancelled 后随 EOF 退出。
        let stop_reason = loop {
            let raw = timeout(Duration::from_secs(20), lines.next_line())
                .await
                .expect("EOF 后 turn 未收敛：EOF 忙等回归")
                .expect("io")
                .expect("stream closed before response");
            let msg: Value = serde_json::from_str(&raw).expect("json");
            if msg.get("method").is_some() {
                continue; // session/update 等通知
            }
            assert_eq!(msg["id"], 2, "unexpected message: {msg}");
            break msg["result"]["stopReason"]
                .as_str()
                .unwrap_or_default()
                .to_string();
        };
        assert_eq!(stop_reason, "cancelled");

        // 服务端读完 EOF 后应自行退出，而不是空转。
        drop(lines);
        timeout(Duration::from_secs(10), server_task)
            .await
            .expect("server did not exit after EOF")
            .expect("join")
            .expect("loop");
        // 修复后 EOF 之后再无读取轮询（旧实现忙等时这里是成百上千次）。
        // 仅剩主循环 break 前的那一次 EOF 探测。
        assert!(
            reads_after_eof.load(Ordering::SeqCst) <= 1,
            "EOF 后仍在轮询读取：忙等回归（{} 次）",
            reads_after_eof.load(Ordering::SeqCst)
        );
    }

    /// 回归：`session/cancel` 必须按 `params.sessionId` 匹配。对其它/未知
    /// 会话（或缺 sessionId）的取消不得打断当前 turn；匹配 sessionId 的
    /// 取消仍然生效。旧实现对任何 session/cancel 都直接 cancel，本用例
    /// 第一个断言（end_turn）会失败。
    #[tokio::test]
    async fn session_cancel_only_matches_current_session_id() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (server_read, mut server_write) = tokio::io::split(server);
        let deps = AcpDeps {
            provider: Arc::new(SlowEchoProvider),
            ..test_deps()
        };
        let server_task = tokio::spawn(async move {
            run_loop(BufReader::new(server_read), &mut server_write, deps).await
        });
        let (client_read, mut client_write) = tokio::io::split(client);
        let mut lines = BufReader::new(client_read).lines();

        // 两个真实会话：A 跑 turn，B 只用来制造「别的会话的取消」。
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":1,"method":"session/new","params":{"cwd":".","mcpServers":[]}}),
        )
        .await;
        let session_a = next_json(&mut lines).await["result"]["sessionId"]
            .as_str()
            .expect("sessionId A")
            .to_string();
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":".","mcpServers":[]}}),
        )
        .await;
        let session_b = next_json(&mut lines).await["result"]["sessionId"]
            .as_str()
            .expect("sessionId B")
            .to_string();
        assert_ne!(session_a, session_b);

        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{
                "sessionId": session_a,
                "prompt": [{"type":"text","text":"keep going"}]
            }}),
        )
        .await;
        // 等 turn 真正开始出文本。
        loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update")
                && msg["params"]["update"]["sessionUpdate"] == "agent_message_chunk"
            {
                break;
            }
        }
        // 依次发：别的会话、未知会话、缺 sessionId——都不应打断 A 的 turn。
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId": session_b}}),
        )
        .await;
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"ghost-session"}}),
        )
        .await;
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","method":"session/cancel"}),
        )
        .await;

        let stop_reason = loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update") {
                continue;
            }
            assert_eq!(msg["id"], 3, "unexpected message: {msg}");
            break msg["result"]["stopReason"]
                .as_str()
                .unwrap_or_default()
                .to_string();
        };
        assert_eq!(
            stop_reason, "end_turn",
            "不匹配的 session/cancel 不应取消当前 turn"
        );

        // 匹配 sessionId 的取消仍然生效。
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{
                "sessionId": session_a,
                "prompt": [{"type":"text","text":"cancel me"}]
            }}),
        )
        .await;
        loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update")
                && msg["params"]["update"]["sessionUpdate"] == "agent_message_chunk"
            {
                break;
            }
        }
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId": session_a}}),
        )
        .await;
        let stop_reason = loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update") {
                continue;
            }
            assert_eq!(msg["id"], 4, "unexpected message: {msg}");
            break msg["result"]["stopReason"]
                .as_str()
                .unwrap_or_default()
                .to_string();
        };
        assert_eq!(stop_reason, "cancelled", "匹配 sessionId 的取消应生效");

        drop(client_write);
        drop(lines);
        let _ = timeout(Duration::from_secs(10), server_task).await;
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

    #[test]
    fn usage_maps_turn_summary() {
        let summary = dtcloud_code_core::agent::TurnSummary {
            duration_ms: 10,
            rounds: 1,
            tool_calls: 0,
            prompt_tokens: 7,
            completion_tokens: 3,
            cached_tokens: 0,
            files_changed: vec![],
            commands: vec![],
        };
        let usage = usage_json(&summary);
        assert_eq!(usage["totalTokens"], 10);
        assert_eq!(usage["inputTokens"], 7);
        assert_eq!(usage["outputTokens"], 3);
    }

    #[test]
    fn unknown_core_error_is_not_a_stop_reason() {
        // 只是类型可用性检查：CoreError 的 Cancelled 分支在 run_prompt 里单独处理。
        let cancelled = CoreError::Cancelled;
        assert!(matches!(cancelled, CoreError::Cancelled));
    }
}

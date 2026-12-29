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
//! 流式合并、S3 权限往返（本文件 + `approver.rs`）、S4 生命周期（cancel /
//! load / resume / list / delete / set_model / set_mode / set_config_option）。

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

/// ACP 会话模式 id：与 Orca 的 interactionModes（build/plan）及本仓
/// `--sandbox` 语义对齐；只暴露这两档，避免把 yolo/auto 权限面交给宿主。
const MODE_PLAN: &str = "plan";
const MODE_BUILD: &str = "build";

/// ACP 自建会话的 id 前缀：sessions.db 与 TUI/WebUI 共用，必须仅暴露/操作
/// 本入口创建的会话，避免宿主 list/delete/load 触及其他入口的会话。
const ACP_SESSION_PREFIX: &str = "acp-";

fn new_acp_session_id() -> String {
    format!(
        "{ACP_SESSION_PREFIX}{}",
        dtcloud_code_core::session_store::new_session_id()
    )
}

fn is_acp_session_id(id: &str) -> bool {
    id.starts_with(ACP_SESSION_PREFIX)
}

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

/// 一个 ACP 会话：Agent + 当前权限模式（session/set_mode 热切换后重建 gate/沙箱）。
struct AcpSession {
    agent: Agent,
    mode: &'static str,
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
    sessions: HashMap<String, AcpSession>,
    broker: approver::PermissionBroker,
    asks: mpsc::UnboundedReceiver<approver::PermissionAsk>,
    /// turn 序号，拼进 `messageId`。
    turn_seq: u64,
    /// agent → client 请求的 id 分配器（权限请求用）。
    request_ids: u64,
    /// 行装配缓冲，挂在 Server 上跨 turn 持久。tokio 的 `read_line` 不是
    /// 取消安全的：select 分支让位时它会丢掉已读到的部分行（文档明说
    /// no guarantees，当前实现把 buf 清空）。改用取消安全的
    /// `read_until(b'\n')`——让位时已读字节留存在本缓冲，下次续读；
    /// 缓冲只保存未终结的部分行，取走整行后清空。
    line_buf: Vec<u8>,
}

impl<R, W> Server<'_, R, W>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    async fn run(mut self) -> anyhow::Result<()> {
        loop {
            if self.reader.read_until(b'\n', &mut self.line_buf).await? == 0 {
                break;
            }
            // read_until 在 '\n' 或 EOF 处停下：缓冲里是一条完整消息（EOF
            // 兜底的未换行尾巴也照常处理）。字节不是合法 UTF-8 时按
            // JSON-RPC 回解析错误——帧对齐仍在，不断连接。
            let raw = match take_line(&mut self.line_buf) {
                Ok(line) => line,
                Err(e) => {
                    write_message(
                        self.writer,
                        &error_response(Value::Null, -32700, format!("parse error: {e}")),
                    )
                    .await?;
                    continue;
                }
            };
            let trimmed = raw.trim();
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
            "session/load" | "session/resume" => self.load_session(&params).await,
            "session/list" => self.list_sessions(&params).await,
            "session/delete" => self.delete_session(&params).await,
            "session/set_model" => self.set_model(&params).await,
            "session/set_mode" => self.set_mode(&params).await,
            "session/set_config_option" => self.set_config_option(&params).await,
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

        let session_id = new_acp_session_id();
        let mode = self.default_mode();
        let agent = self.build_agent(session_id.clone(), mode);
        let config_options = self.config_options_for(&agent);
        self.sessions
            .insert(session_id.clone(), AcpSession { agent, mode });
        Ok(json!({
            "sessionId": session_id,
            "modes": modes_json(mode),
            "configOptions": config_options
        }))
    }

    fn default_mode(&self) -> &'static str {
        if self.deps.sandbox_mode.is_read_only() {
            MODE_PLAN
        } else {
            MODE_BUILD
        }
    }

    /// 当前活跃 provider 的模型菜单（ACP `configOptions` 的 model select）。
    /// 只列同一 endpoint 的 provider 声明的模型，与 `/model` 语义一致。
    fn model_config_options(&self, current_model: &str) -> Vec<Value> {
        let mut models: Vec<String> = Vec::new();
        let entry = self
            .deps
            .config
            .providers
            .iter()
            .find(|p| p.name == self.deps.config.default_model)
            .or_else(|| self.deps.config.providers.first());
        if let Some(entry) = entry {
            let default = entry.model.trim();
            if !default.is_empty() {
                models.push(default.to_string());
            }
            for model in &entry.models {
                let model = model.trim();
                if !model.is_empty() && !models.iter().any(|m| m == model) {
                    models.push(model.to_string());
                }
            }
        }
        let current = current_model.trim();
        if !current.is_empty() && !models.iter().any(|m| m == current) {
            models.push(current.to_string());
        }
        let options: Vec<Value> = models
            .into_iter()
            .map(|m| json!({ "value": m, "name": m }))
            .collect();
        vec![json!({
            "id": "model",
            "name": "Model",
            "description": "当前会话模型",
            "category": "model",
            "type": "select",
            "currentValue": current_model,
            "options": options
        })]
    }

    fn config_options_for(&self, agent: &Agent) -> Vec<Value> {
        self.model_config_options(agent.effective_model())
    }

    /// 模式 → (文件沙箱, 审批策略)。只暴露 plan/build 两档；两者都保留
    /// 可拒绝的审批门（不暴露 yolo/never）。
    fn mode_spec(
        &self,
        mode_id: &str,
    ) -> Option<(
        dtcloud_code_permission::SandboxMode,
        dtcloud_code_permission::ApprovalPolicy,
    )> {
        match mode_id {
            MODE_PLAN => Some((
                dtcloud_code_permission::SandboxMode::ReadOnly,
                dtcloud_code_permission::ApprovalPolicy::Untrusted,
            )),
            MODE_BUILD => Some((
                if self.deps.sandbox_mode.is_read_only() {
                    dtcloud_code_permission::SandboxMode::WorkspaceWrite
                } else {
                    self.deps.sandbox_mode
                },
                self.deps.approval_policy,
            )),
            _ => None,
        }
    }

    /// 按模式装配一个 ACP session 的 Agent（session/new 与 load/resume 共用）。
    fn build_agent(&self, session_id: String, mode: &'static str) -> Agent {
        let (sandbox_mode, approval_policy) = self
            .mode_spec(mode)
            .unwrap_or((self.deps.sandbox_mode, self.deps.approval_policy));
        let agent_config = AgentConfig {
            bg_concurrency: self.deps.config.agent.bg_concurrency,
            allow_nested_bg: self.deps.config.agent.allow_nested_bg,
            max_steps: self.deps.max_steps,
            system_prompt: self.deps.system_prompt.clone(),
            session_id,
            ..AgentConfig::default()
        };
        // 与 serve/feishu 共用装配入口；gate 换成 ACP 版（宿主裁决）。
        let mut assembly = super::AgentAssembly::new(&self.deps.config);
        assembly.sandbox_mode = sandbox_mode;
        assembly.approval_policy = approval_policy;
        assembly.gate_override = Some(Some(Arc::new(self.acp_gate_for(approval_policy))));
        super::assemble_agent(
            self.deps.provider.clone(),
            self.deps.registry.clone(),
            agent_config,
            assembly,
        )
    }

    /// 与其它入口同源策略、但把 Ask 交给 ACP 宿主的权限门。
    fn acp_gate_for(
        &self,
        approval_policy: dtcloud_code_permission::ApprovalPolicy,
    ) -> dtcloud_code_permission::Gate {
        let (mode, edit_mode, bash_mode) = dtcloud_code_permission::resolve_dual_modes(
            approval_policy,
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

    /// `session/load` / `session/resume`：按已有 sessionId 复活 Agent 历史。
    /// 已在本连接里注册的会话直接返回当前 modes；否则从 sessions.db 读取
    /// （同步 SQLite 放 spawn_blocking）并安装到新 Agent。
    async fn load_session(&mut self, params: &Value) -> Result<Value, RpcError> {
        let session_id = required_session_id(params)?;
        if !is_acp_session_id(&session_id) {
            return Err(RpcError::invalid_params(format!(
                "unknown session: {session_id}"
            )));
        }
        if !self.sessions.contains_key(&session_id) {
            // 同进程其它 ACP 会话可能还在 50ms 批写窗口里，先屏障再读库。
            dtcloud_code_core::agent::batcher::flush_barrier().await;
            let id = session_id.clone();
            let messages = tokio::task::spawn_blocking(move || {
                dtcloud_code_core::session_store::load_session(&id)
            })
            .await
            .map_err(|e| RpcError::new(-32603, format!("session load task failed: {e}")))?
            .map_err(|e| RpcError::new(-32603, format!("session load failed: {e}")))?;
            if messages.is_empty() {
                return Err(RpcError::invalid_params(format!(
                    "unknown session: {session_id}"
                )));
            }
            let mode = self.default_mode();
            let mut agent = self.build_agent(session_id.clone(), mode);
            agent.install_session_messages(messages);
            self.sessions
                .insert(session_id.clone(), AcpSession { agent, mode });
        }
        let mode = self
            .sessions
            .get(&session_id)
            .map(|s| s.mode)
            .unwrap_or_else(|| self.default_mode());
        let config_options = self
            .sessions
            .get(&session_id)
            .map(|s| self.config_options_for(&s.agent))
            .unwrap_or_else(|| self.model_config_options(self.deps.provider.model()));
        Ok(json!({
            "modes": modes_json(mode),
            "configOptions": config_options
        }))
    }

    /// `session/list`：列出 sessions.db 里的会话（Orca 历史会话选择器）。
    async fn list_sessions(&mut self, _params: &Value) -> Result<Value, RpcError> {
        // 保证刚结束的 turn 消息已落盘，list 结果不滞后于 prompt 响应。
        dtcloud_code_core::agent::batcher::flush_barrier().await;
        let sessions = tokio::task::spawn_blocking(dtcloud_code_core::session_store::list_sessions)
            .await
            .map_err(|e| RpcError::new(-32603, format!("session list task failed: {e}")))?
            .map_err(|e| RpcError::new(-32603, format!("session list failed: {e}")))?;
        let cwd = self.deps.cwd.to_string_lossy().into_owned();
        let items: Vec<Value> = sessions
            .into_iter()
            .filter(|s| is_acp_session_id(&s.id))
            .map(|s| json!({ "sessionId": s.id, "cwd": cwd }))
            .collect();
        Ok(json!({ "sessions": items }))
    }

    /// `session/delete`：从 sessions.db 与会话表移除（只允许删 ACP 自建会话）。
    async fn delete_session(&mut self, params: &Value) -> Result<Value, RpcError> {
        let session_id = required_session_id(params)?;
        if !is_acp_session_id(&session_id) {
            return Err(RpcError::invalid_params(format!(
                "not an ACP session: {session_id}"
            )));
        }
        // 先摘掉内存会话并冲掉批写队列，避免删除后 50ms 窗口内的落盘
        // 把刚删的会话重新插回去。
        self.sessions.remove(&session_id);
        dtcloud_code_core::agent::batcher::flush_barrier().await;
        let id = session_id.clone();
        tokio::task::spawn_blocking(move || dtcloud_code_core::session_store::delete_session(&id))
            .await
            .map_err(|e| RpcError::new(-32603, format!("session delete task failed: {e}")))?
            .map_err(|e| RpcError::new(-32603, format!("session delete failed: {e}")))?;
        Ok(json!({}))
    }

    /// `session/set_model`：切换当前会话的 per-request 模型覆盖。
    async fn set_model(&mut self, params: &Value) -> Result<Value, RpcError> {
        let session_id = required_session_id(params)?;
        let model_id = params
            .get("modelId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .ok_or_else(|| RpcError::invalid_params("missing modelId"))?
            .to_string();
        let current_model = {
            let session = self.sessions.get_mut(&session_id).ok_or_else(|| {
                RpcError::invalid_params(format!("unknown session: {session_id}"))
            })?;
            session.agent.set_model_override(Some(model_id));
            session.agent.effective_model().to_string()
        };
        let config_options = self.model_config_options(&current_model);
        let note = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": session_id,
                "update": updates::config_option_update(config_options)
            }
        });
        let _ = write_message(&mut *self.writer, &note).await;
        Ok(json!({}))
    }

    /// `session/set_mode`：热切 plan/build，重建 gate 与文件/网络沙箱并通知宿主。
    async fn set_mode(&mut self, params: &Value) -> Result<Value, RpcError> {
        let session_id = required_session_id(params)?;
        let mode_id = params
            .get("modeId")
            .and_then(Value::as_str)
            .map(str::trim)
            .ok_or_else(|| RpcError::invalid_params("missing modeId"))?;
        let mode = match mode_id {
            MODE_PLAN => MODE_PLAN,
            MODE_BUILD => MODE_BUILD,
            other => {
                return Err(RpcError::invalid_params(format!(
                    "unknown mode: {other} (expected plan or build)"
                )));
            }
        };
        let (sandbox_mode, approval_policy) = self
            .mode_spec(mode)
            .ok_or_else(|| RpcError::invalid_params(format!("unknown mode: {mode}")))?;
        let gate = self.acp_gate_for(approval_policy);
        let sandbox = super::build_sandbox(&self.deps.config, sandbox_mode);
        let network = super::build_network_sandbox(&self.deps.config, sandbox_mode);
        {
            let session = self.sessions.get_mut(&session_id).ok_or_else(|| {
                RpcError::invalid_params(format!("unknown session: {session_id}"))
            })?;
            session.mode = mode;
            session.agent.set_permission_gate(Some(Arc::new(gate)));
            session.agent.set_sandbox(sandbox);
            session.agent.set_network_sandbox(network);
        }
        let note = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": session_id,
                "update": updates::current_mode_update(mode)
            }
        });
        let _ = write_message(&mut *self.writer, &note).await;
        Ok(json!({}))
    }

    /// `session/set_config_option`：兼容宿主通过通用配置项入口改 model/mode。
    async fn set_config_option(&mut self, params: &Value) -> Result<Value, RpcError> {
        let session_id = required_session_id(params)?;
        let config_id = params
            .get("configId")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::invalid_params("missing configId"))?;
        let value = params.get("value").cloned().unwrap_or(Value::Null);
        match config_id {
            "model" => {
                let model_id = value
                    .as_str()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .ok_or_else(|| RpcError::invalid_params("model value must be non-empty"))?;
                let current_model = {
                    let session = self.sessions.get_mut(&session_id).ok_or_else(|| {
                        RpcError::invalid_params(format!("unknown session: {session_id}"))
                    })?;
                    session.agent.set_model_override(Some(model_id.to_string()));
                    session.agent.effective_model().to_string()
                };
                let config_options = self.model_config_options(&current_model);
                Ok(json!({ "configOptions": config_options }))
            }
            "mode" => {
                let mode_id = value
                    .as_str()
                    .ok_or_else(|| RpcError::invalid_params("mode value must be a string"))?;
                let mode_params = json!({ "sessionId": session_id, "modeId": mode_id });
                self.set_mode(&mode_params).await?;
                let config_options = self
                    .sessions
                    .get(&session_id)
                    .map(|s| self.config_options_for(&s.agent))
                    .unwrap_or_default();
                Ok(json!({ "configOptions": config_options }))
            }
            other => Err(RpcError::invalid_params(format!(
                "unknown configId: {other}"
            ))),
        }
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

        let session = self
            .sessions
            .get_mut(&session_id)
            .ok_or_else(|| RpcError::invalid_params(format!("unknown session: {session_id}")))?;
        let agent = &mut session.agent;

        // 取消令牌要在把 agent 借给 turn future 之前取好：future 存活期间
        // 不能再借 `&agent`（`Agent::cancel_token` 要 &self）。
        let cancel = agent.cancel_token();
        let (tx, mut rx) = mpsc::unbounded_channel();
        agent.swap_chunk_sender(Some(tx));

        let mut projector = updates::UpdateProjector::new(message_id);
        let mut summary = None;
        let mut pending: HashMap<u64, tokio::sync::oneshot::Sender<Approval>> = HashMap::new();
        // 宿主输入不可再读（EOF 或读取错误）：置位后禁用 select 的读分支。
        // EOF 之后 read_until 恒立即返回 0，读分支继续留在 select 里会让
        // 循环空转忙等——turn 收敛慢时进程打满 CPU，单线程运行时下还会饿死
        // 其它任务，令 turn 永远无法收敛。
        let mut host_gone = false;
        // 读取错误 ≠ EOF：不能当成宿主消失静默吞掉（空闲主循环对读取错误
        // 是按 `?` 传播的）。记下来，turn 收敛后按传输失败回给宿主。
        let mut read_error: Option<std::io::Error> = None;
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
                    // 读分支用取消安全的 read_until：让位时半行留存在
                    // Server 的行缓冲里，turn 结束后由空闲主循环续读拼回，
                    // 不丢帧（read_line 在这里会让位丢数据）。
                    read = self.reader.read_until(b'\n', &mut self.line_buf), if !host_gone => {
                        match read {
                            // 宿主进程没了：取消 turn，等它收敛后返回；
                            // 此后不再读（见 host_gone 上的说明）。
                            Ok(0) => {
                                host_gone = true;
                                cancel.cancel();
                            }
                            Ok(_) => {
                                let raw = match take_line(&mut self.line_buf) {
                                    Ok(line) => line,
                                    Err(e) => {
                                        // 字节层畸形：帧对齐仍在，按 JSON-RPC
                                        // 回解析错误，不打断当前 turn。
                                        let _ = write_message(
                                            &mut *self.writer,
                                            &error_response(
                                                Value::Null,
                                                -32700,
                                                format!("parse error: {e}"),
                                            ),
                                        )
                                        .await;
                                        continue;
                                    }
                                };
                                let raw = raw.trim();
                                if raw.is_empty() {
                                    continue;
                                }
                                // 畸形 JSON 不打断 turn，但按 JSON-RPC 回
                                // -32700（id 为 null），与空闲主循环一致。
                                let message = match serde_json::from_str::<Value>(raw) {
                                    Ok(message) => message,
                                    Err(e) => {
                                        let _ = write_message(
                                            &mut *self.writer,
                                            &error_response(
                                                Value::Null,
                                                -32700,
                                                format!("parse error: {e}"),
                                            ),
                                        )
                                        .await;
                                        continue;
                                    }
                                };
                                match message.get("method").and_then(Value::as_str) {
                                    // 对我们请求的回包：按 id 配对权限回包；
                                    // 配不上的（迟到/不认识）直接丢弃。
                                    None => {
                                        if let Some(id) =
                                            message.get("id").and_then(Value::as_u64)
                                        {
                                            if let Some(reply) = pending.remove(&id) {
                                                let decision = message
                                                    .get("result")
                                                    .map(approver::outcome_to_approval)
                                                    .unwrap_or(Approval::Deny);
                                                let _ = reply.send(decision);
                                            }
                                        }
                                    }
                                    // 只取消与当前 turn 匹配的会话：多会话时，
                                    // 对其它/未知会话（或缺 sessionId）的取消
                                    // 不能误伤正在跑的 turn（ACP 的
                                    // session/cancel 是带 sessionId 的通知）。
                                    Some("session/cancel") => {
                                        let target = message
                                            .get("params")
                                            .and_then(|p| p.get("sessionId"))
                                            .and_then(Value::as_str);
                                        if target == Some(session_id.as_str()) {
                                            cancel.cancel();
                                        }
                                    }
                                    // 同一会话同一时刻只跑一个 turn（对齐
                                    // dsh）：turn 期间到达的 prompt 一律按
                                    // 繁忙拒绝，宿主收到错误后可重发；turn
                                    // 结束后才到达的由空闲主循环当新 turn 执行。
                                    Some("session/prompt") => {
                                        if let Some(id) = message.get("id").cloned() {
                                            let response = error_response(
                                                id,
                                                -32600,
                                                "a turn is already in flight; resend after it finishes",
                                            );
                                            let _ =
                                                write_message(&mut *self.writer, &response)
                                                    .await;
                                        }
                                    }
                                    // 其它带 id 的请求：单 turn 架构下 turn
                                    // 期间不服务——已知方法按繁忙拒绝；未知
                                    // 方法按 JSON-RPC 语义回 -32601。通知
                                    //（无 id）按协议不回包。
                                    Some(method) => {
                                        if let Some(id) = message.get("id").cloned() {
                                            let (code, text) = match method {
                                                "initialize"
                                                | "session/new"
                                                | "session/load"
                                                | "session/resume"
                                                | "session/list"
                                                | "session/delete"
                                                | "session/set_model"
                                                | "session/set_mode"
                                                | "session/set_config_option" => (
                                                    -32600,
                                                    "a turn is already in flight; retry after it finishes"
                                                        .to_string(),
                                                ),
                                                other => {
                                                    (-32601, format!("method not found: {other}"))
                                                }
                                            };
                                            let response = error_response(id, code, text);
                                            let _ = write_message(&mut *self.writer, &response)
                                                .await;
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                host_gone = true;
                                read_error = Some(e);
                                cancel.cancel();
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

        // 传输层读失败已让 turn 按取消收敛；这里不伪造 stopReason，按
        // JSON-RPC 错误报给宿主。连接是否继续由空闲主循环的下一次读取
        // 裁决（持续错误会在那里按既有 `?` 语义传播退出）。
        if let Some(e) = read_error {
            return Err(RpcError::new(-32603, format!("stdin read failed: {e}")));
        }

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
        line_buf: Vec::new(),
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
            "loadSession": true,
            "promptCapabilities": {
                "image": false,
                "audio": false,
                "embeddedContext": false
            },
            "mcpCapabilities": { "http": false, "sse": false, "acp": false },
            // list/delete/resume 已实现（映射 sessions.db）；fork/close 不支持。
            "sessionCapabilities": {
                "list": {},
                "delete": {},
                "resume": {}
            }
        },
        "authMethods": []
    })
}

/// ACP session 的 modes 状态块（Orca 用 build/plan 映射其交互模式）。
fn modes_json(current_mode_id: &str) -> Value {
    json!({
        "currentModeId": current_mode_id,
        "availableModes": [
            {
                "id": MODE_PLAN,
                "name": "Plan",
                "description": "只读 + 权限询问：审查与探索"
            },
            {
                "id": MODE_BUILD,
                "name": "Build",
                "description": "工作区写入 + 权限询问"
            }
        ]
    })
}

fn required_session_id(params: &Value) -> Result<String, RpcError> {
    params
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .ok_or_else(|| RpcError::invalid_params("missing sessionId"))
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

/// 取走并清空行缓冲，解码成 UTF-8。`read_until` 返回后缓冲要么以 '\n'
/// 结尾、要么是 EOF 兜底的最后一行。字节不合法时返回 Err——此时字节已被
/// 消费、帧对齐保持，按解析错误上报即可，不丢连接。
fn take_line(buf: &mut Vec<u8>) -> Result<String, String> {
    let bytes = std::mem::take(buf);
    String::from_utf8(bytes).map_err(|e| format!("invalid utf-8 in line: {e}"))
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
    use std::collections::VecDeque;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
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

    /// 测试放行（Notify）之前停在 provider.stream() 里不发任何 chunk——
    /// 给「turn 进行中」留出任意长度的编排窗口；放行后发一轮文本并正常
    /// 收尾（end_turn，而非走取消路径）。
    struct GatedProvider {
        /// stream() 已被调用（turn 已进入 provider）。
        ack_tx: mpsc::UnboundedSender<()>,
        release: Arc<tokio::sync::Notify>,
    }

    #[async_trait]
    impl Provider for GatedProvider {
        fn name(&self) -> &str {
            "gated"
        }
        fn model(&self) -> &str {
            "gated-model"
        }
        async fn stream(
            &self,
            _request: Request,
            _cancel: CancellationToken,
        ) -> CoreResult<mpsc::Receiver<CoreResult<Chunk>>> {
            let (tx, rx) = mpsc::channel(4);
            let ack_tx = self.ack_tx.clone();
            let release = Arc::clone(&self.release);
            tokio::spawn(async move {
                let _ = ack_tx.send(());
                release.notified().await;
                let _ = tx.send(Ok(Chunk::TextDelta("gated turn".into()))).await;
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

    /// 测试专用的宿主输入源：测试按 chunk 推字节，reader 在 fill_buf 里
    /// 逐个投递；队列空且未封口时挂起等推。每个 chunk 可带 oneshot 回执
    /// ——被 reader 取走时兑现，测试据此对齐「字节已进入服务端行缓冲」
    /// 的时序（单线程 runtime 下无竞态）。还能注入一次读取错误，复现
    /// 传输层故障。用它替代 duplex 写入，是因为 chunk 交付时机必须由测试
    /// 精确控制（半行、错误注入都做不到「写完即知已读」）。
    #[derive(Clone)]
    struct FedReader {
        state: Arc<Mutex<FedInput>>,
        /// 已从共享队列取出的当前 chunk；`poll_fill_buf` 返回的切片必须
        /// 借用 self 的字段（不能借用临时 MutexGuard），所以 staging 放在
        /// reader 本体上。clone 出来的句柄只负责 push，不做读取。
        current: Vec<u8>,
        pos: usize,
    }

    /// 共享推送状态：只有 test 句柄写、reader 读的字段才进锁。
    struct FedInput {
        queue: VecDeque<(Vec<u8>, Option<tokio::sync::oneshot::Sender<()>>)>,
        waker: Option<std::task::Waker>,
        closed: bool,
        fail: Option<std::io::Error>,
    }

    impl FedReader {
        fn new() -> Self {
            Self {
                state: Arc::new(Mutex::new(FedInput {
                    queue: VecDeque::new(),
                    waker: None,
                    closed: false,
                    fail: None,
                })),
                current: Vec::new(),
                pos: 0,
            }
        }

        /// 推一个 chunk；返回的回执在 reader 取走 chunk 时兑现。
        fn push(&self, chunk: &[u8]) -> tokio::sync::oneshot::Receiver<()> {
            let (tx, rx) = tokio::sync::oneshot::channel();
            let waker = {
                let mut st = self.state.lock().expect("fed input");
                st.queue.push_back((chunk.to_vec(), Some(tx)));
                st.waker.take()
            };
            if let Some(w) = waker {
                w.wake();
            }
            rx
        }

        /// 封口：之后读到 EOF。
        fn close(&self) {
            let waker = {
                let mut st = self.state.lock().expect("fed input");
                st.closed = true;
                st.waker.take()
            };
            if let Some(w) = waker {
                w.wake();
            }
        }

        /// 注入一次读取错误（下一次 fill_buf 返回 Err）。
        fn fail_next_read(&self, error: std::io::Error) {
            let waker = {
                let mut st = self.state.lock().expect("fed input");
                st.fail = Some(error);
                st.waker.take()
            };
            if let Some(w) = waker {
                w.wake();
            }
        }
    }

    impl AsyncRead for FedReader {
        fn poll_read(
            self: Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            let this = self.get_mut();
            let n = {
                // &mut *this 重借用：Pin::new(this) 会把 `this` 本身 move 走，
                // consume 就没法再用它了。
                let slice = match std::task::ready!(Pin::new(&mut *this).poll_fill_buf(cx))? {
                    // EOF：不填充直接返回。
                    [] => return std::task::Poll::Ready(Ok(())),
                    slice => slice,
                };
                let n = slice.len().min(buf.remaining());
                buf.put_slice(&slice[..n]);
                n
            };
            Pin::new(this).consume(n);
            std::task::Poll::Ready(Ok(()))
        }
    }

    impl AsyncBufRead for FedReader {
        fn poll_fill_buf(
            self: Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<&[u8]>> {
            let this = self.get_mut();
            loop {
                // 剩余 staging 先服务：返回的切片借用 this.current（self 的
                // 字段），满足 poll_fill_buf 的借用约定。
                if this.pos < this.current.len() {
                    return std::task::Poll::Ready(Ok(&this.current[this.pos..]));
                }
                let mut st = this.state.lock().expect("fed input");
                if let Some(err) = st.fail.take() {
                    return std::task::Poll::Ready(Err(err));
                }
                if let Some((chunk, ack)) = st.queue.pop_front() {
                    if let Some(ack) = ack {
                        let _ = ack.send(());
                    }
                    this.current = chunk;
                    this.pos = 0;
                    // 空 chunk 不是 EOF（fill_buf 返回空切片按约定表示
                    // EOF），跳过它继续取下一条。
                    if !this.current.is_empty() {
                        return std::task::Poll::Ready(Ok(&this.current[..]));
                    }
                    continue;
                }
                if st.closed {
                    return std::task::Poll::Ready(Ok(&[]));
                }
                st.waker = Some(cx.waker().clone());
                return std::task::Poll::Pending;
            }
        }

        fn consume(self: Pin<&mut Self>, amt: usize) {
            let this = self.get_mut();
            this.pos += amt;
        }
    }

    type HostLines = tokio::io::Lines<BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>>;

    fn line_bytes(value: Value) -> Vec<u8> {
        let mut text = serde_json::to_string(&value).expect("encode");
        text.push('\n');
        text.into_bytes()
    }

    /// 等服务端把推入的 chunk 取走（字节已进入行缓冲）。
    async fn consumed(rx: tokio::sync::oneshot::Receiver<()>) {
        timeout(Duration::from_secs(20), rx)
            .await
            .expect("chunk 未被服务端读取")
            .expect("ack channel");
    }

    /// FedReader 输入源的公共编排：推 initialize / session/new 并回读两个
    /// 响应，再推 session/prompt。prompt 行要带真实 sessionId，只能在拿到
    /// session/new 响应后构造——这也是必须用可控输入源的原因之一。
    async fn fed_setup(reader: &FedReader, lines: &mut HostLines, prompt_text: &str) -> String {
        let ack = reader.push(&line_bytes(json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}
        })));
        let init = next_json(lines).await;
        assert_eq!(init["id"], 1);
        consumed(ack).await;

        let ack = reader.push(&line_bytes(json!({
            "jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": "."}
        })));
        let created = next_json(lines).await;
        let session_id = created["result"]["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string();
        consumed(ack).await;

        let ack = reader.push(&line_bytes(json!({
            "jsonrpc": "2.0", "id": 3, "method": "session/prompt",
            "params": {
                "sessionId": session_id.clone(),
                "prompt": [{"type": "text", "text": prompt_text}]
            }
        })));
        consumed(ack).await;
        session_id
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

    /// 记录每次请求的 model 与消息文本，用于 S4 的 set_model / load 历史回归。
    struct CaptureProvider {
        models: Arc<Mutex<Vec<Option<String>>>>,
        transcripts: Arc<Mutex<Vec<Vec<String>>>>,
    }

    #[async_trait]
    impl Provider for CaptureProvider {
        fn name(&self) -> &str {
            "capture"
        }
        fn model(&self) -> &str {
            "capture-model"
        }
        async fn stream(
            &self,
            request: Request,
            _cancel: CancellationToken,
        ) -> CoreResult<mpsc::Receiver<CoreResult<Chunk>>> {
            self.models.lock().unwrap().push(request.model.clone());
            self.transcripts
                .lock()
                .unwrap()
                .push(request.messages.iter().map(|m| m.content.clone()).collect());
            let (tx, rx) = mpsc::channel(4);
            tokio::spawn(async move {
                let _ = tx.send(Ok(Chunk::TextDelta("captured".into()))).await;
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

    /// 读下一个 JSON-RPC 响应，跳过服务端主动发的通知（session/update）。
    async fn next_response<R: AsyncBufRead + Unpin>(lines: &mut tokio::io::Lines<R>) -> Value {
        loop {
            let msg = next_json(lines).await;
            if msg.get("method").is_none() {
                return msg;
            }
        }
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

    /// 回归：turn 期间的畸形 JSON 按 JSON-RPC 回 -32700（id 为 null），未知
    /// 方法的请求回 -32601，未知通知按协议不回包；三者都不打断 turn。旧
    /// 实现对畸形输入一概静默、对未知方法错回 -32600「prompt 已在跑」。
    #[tokio::test]
    async fn malformed_input_mid_turn_gets_jsonrpc_errors() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (_server_read, mut server_write) = tokio::io::split(server);
        let (client_read, _client_write) = tokio::io::split(client);
        let mut lines = BufReader::new(client_read).lines();
        let reader = FedReader::new();
        let deps = AcpDeps {
            provider: Arc::new(SlowEchoProvider),
            ..test_deps()
        };
        let server_reader = reader.clone();
        let server_task =
            tokio::spawn(async move { run_loop(server_reader, &mut server_write, deps).await });

        fed_setup(&reader, &mut lines, "keep going").await;
        // 等 turn 真正开始出文本。
        loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update")
                && msg["params"]["update"]["sessionUpdate"] == "agent_message_chunk"
            {
                break;
            }
        }

        // 畸形 JSON（Value 表示不了，直接推原始字节）、未知方法请求、未知通知。
        // 回执不等待：这几个用例靠响应顺序对齐，不靠 ack 时序。
        let _ack = reader.push(b"{\"jsonrpc\":\"2.0\",\"id\":\n");
        // 回执不等待：这几个用例靠响应顺序对齐，不靠 ack 时序。
        let _ack = reader.push(&line_bytes(json!({
            "jsonrpc": "2.0", "id": 21, "method": "session/fork", "params": {}
        })));
        // 回执不等待：这几个用例靠响应顺序对齐，不靠 ack 时序。
        let _ack = reader.push(&line_bytes(json!({
            "jsonrpc": "2.0", "method": "host/heartbeat", "params": {}
        })));

        let mut saw_parse_error = false;
        let mut saw_method_not_found = false;
        let stop_reason = loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update") {
                continue;
            }
            if msg.get("error").is_some() {
                if msg["id"].as_i64() == Some(21) {
                    assert_eq!(msg["error"]["code"], -32601, "未知方法应回 -32601: {msg}");
                    saw_method_not_found = true;
                } else if msg["id"].is_null() {
                    assert_eq!(msg["error"]["code"], -32700, "畸形 JSON 应回 -32700: {msg}");
                    assert!(!saw_parse_error, "畸形输入只应有一条 -32700");
                    saw_parse_error = true;
                } else {
                    panic!("unexpected error response: {msg}");
                }
                continue;
            }
            assert_eq!(msg["id"], 3, "unexpected message: {msg}");
            break msg["result"]["stopReason"]
                .as_str()
                .unwrap_or_default()
                .to_string();
        };
        assert!(saw_parse_error, "turn 期间的畸形 JSON 必须回 -32700");
        assert!(saw_method_not_found, "turn 期间的未知方法请求必须回 -32601");
        assert_eq!(stop_reason, "end_turn", "畸形输入不得打断 turn");

        reader.close();
        drop(lines);
        timeout(Duration::from_secs(10), server_task)
            .await
            .expect("server did not exit")
            .expect("join")
            .expect("loop");
    }

    /// 回归（钉住语义）：turn 期间同会话的 session/prompt 按 -32600 拒绝
    /// （对齐 dsh 单 turn 语义）；turn 结束后到达的 prompt 由空闲主循环
    /// 当下一轮 turn 正常执行——不会被当成无关消息吞掉。
    #[tokio::test]
    async fn prompt_mid_turn_is_rejected_and_next_prompt_runs() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (_server_read, mut server_write) = tokio::io::split(server);
        let (client_read, _client_write) = tokio::io::split(client);
        let mut lines = BufReader::new(client_read).lines();
        let reader = FedReader::new();
        let deps = AcpDeps {
            provider: Arc::new(SlowEchoProvider),
            ..test_deps()
        };
        let server_reader = reader.clone();
        let server_task =
            tokio::spawn(async move { run_loop(server_reader, &mut server_write, deps).await });

        let session_id = fed_setup(&reader, &mut lines, "first").await;
        loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update")
                && msg["params"]["update"]["sessionUpdate"] == "agent_message_chunk"
            {
                break;
            }
        }

        // turn 进行中再来一条同会话 prompt → -32600。
        // 回执不等待：这几个用例靠响应顺序对齐，不靠 ack 时序。
        let _ack = reader.push(&line_bytes(json!({
            "jsonrpc": "2.0", "id": 99, "method": "session/prompt",
            "params": {
                "sessionId": session_id.clone(),
                "prompt": [{"type": "text", "text": "too early"}]
            }
        })));
        let stop_reason = loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update") {
                continue;
            }
            if msg["id"].as_i64() == Some(99) {
                assert_eq!(
                    msg["error"]["code"], -32600,
                    "turn 期间的 prompt 应被拒绝: {msg}"
                );
                continue;
            }
            assert_eq!(msg["id"], 3, "unexpected message: {msg}");
            break msg["result"]["stopReason"]
                .as_str()
                .unwrap_or_default()
                .to_string();
        };
        assert_eq!(stop_reason, "end_turn");

        // turn 结束后：新 prompt 由主循环当下一轮 turn 正常执行。
        // 回执不等待：这几个用例靠响应顺序对齐，不靠 ack 时序。
        let _ack = reader.push(&line_bytes(json!({
            "jsonrpc": "2.0", "id": 5, "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{"type": "text", "text": "second"}]
            }
        })));
        let stop_reason = loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update") {
                continue;
            }
            assert_eq!(msg["id"], 5, "unexpected message: {msg}");
            break msg["result"]["stopReason"]
                .as_str()
                .unwrap_or_default()
                .to_string();
        };
        assert_eq!(stop_reason, "end_turn", "turn 尾部/之后的 prompt 应被执行");

        reader.close();
        drop(lines);
        timeout(Duration::from_secs(10), server_task)
            .await
            .expect("server did not exit")
            .expect("join")
            .expect("loop");
    }

    /// 回归（评审点3）：turn 尾部到达、行又被 turn 结束拆开的同会话
    /// prompt，不得被空闲主循环当成无关消息吞掉——半行留存在 Server 行
    /// 缓冲，拼回完整帧后当下一轮 turn 执行。旧实现在这丢掉前半行，宿主
    /// 的 prompt 永远得不到响应。
    #[tokio::test]
    async fn prompt_line_split_across_turn_end_runs_as_next_turn() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (_server_read, mut server_write) = tokio::io::split(server);
        let (client_read, _client_write) = tokio::io::split(client);
        let mut lines = BufReader::new(client_read).lines();
        let reader = FedReader::new();
        let (turn_ack_tx, mut turn_ack_rx) = mpsc::unbounded_channel();
        let release = Arc::new(tokio::sync::Notify::new());
        let deps = AcpDeps {
            provider: Arc::new(GatedProvider {
                ack_tx: turn_ack_tx,
                release: Arc::clone(&release),
            }),
            ..test_deps()
        };
        let server_reader = reader.clone();
        let server_task =
            tokio::spawn(async move { run_loop(server_reader, &mut server_write, deps).await });

        let session_id = fed_setup(&reader, &mut lines, "go").await;
        // 第一个 turn 已停在 provider 里等放行。
        timeout(Duration::from_secs(5), turn_ack_rx.recv())
            .await
            .expect("turn 未启动")
            .expect("ack channel");

        // 推入半条同会话 prompt（无换行）：被 turn 读分支收进行缓冲。
        let prompt_line = line_bytes(json!({
            "jsonrpc": "2.0", "id": 7, "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{"type": "text", "text": "tail prompt"}]
            }
        }));
        // 尾部 4 字节（`]}}\n`）留作后半段，前半段没有换行符。
        let (part1, part2) = prompt_line.split_at(prompt_line.len() - 4);
        consumed(reader.push(part1)).await;

        // 放行 turn → 正常收敛 end_turn（半行必须原样留在行缓冲里）。
        release.notify_one();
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
        assert_eq!(stop_reason, "end_turn");

        // 后半段到达：空闲主循环拼回完整 prompt 并当新 turn 执行（第二个
        // turn 用的还是 GatedProvider，同样直接放行）。
        release.notify_one();
        consumed(reader.push(part2)).await;
        let stop_reason = loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update") {
                continue;
            }
            assert_eq!(msg["id"], 7, "unexpected message: {msg}");
            break msg["result"]["stopReason"]
                .as_str()
                .unwrap_or_default()
                .to_string();
        };
        assert_eq!(stop_reason, "end_turn", "拆散的 prompt 必须拼回完整帧执行");

        reader.close();
        drop(lines);
        timeout(Duration::from_secs(10), server_task)
            .await
            .expect("server did not exit")
            .expect("join")
            .expect("loop");
    }

    /// 回归：宿主一条消息被拆成两半，中间 turn 结束。tokio 的 `read_line`
    /// 不是取消安全的——select 分支让位/结束时半行数据随 future 内部缓冲
    /// 丢弃（文档明说 no guarantees）；旧实现的 turn 局部行缓冲又随
    /// run_prompt 返回丢弃，剩余半行被空闲主循环误读成 parse error。新
    /// 实现用取消安全的 `read_until` + Server 级行缓冲：半行留存活，turn
    /// 结束后拼回完整帧正常处理。
    #[tokio::test]
    async fn host_line_split_across_turn_end_is_not_lost() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (_server_read, mut server_write) = tokio::io::split(server);
        let (client_read, _client_write) = tokio::io::split(client);
        let mut lines = BufReader::new(client_read).lines();
        let reader = FedReader::new();
        let (turn_ack_tx, mut turn_ack_rx) = mpsc::unbounded_channel();
        let release = Arc::new(tokio::sync::Notify::new());
        let deps = AcpDeps {
            provider: Arc::new(GatedProvider {
                ack_tx: turn_ack_tx,
                release: Arc::clone(&release),
            }),
            ..test_deps()
        };
        let server_reader = reader.clone();
        let server_task =
            tokio::spawn(async move { run_loop(server_reader, &mut server_write, deps).await });

        fed_setup(&reader, &mut lines, "go").await;
        // turn 已停在 provider 里等放行。
        timeout(Duration::from_secs(5), turn_ack_rx.recv())
            .await
            .expect("turn 未启动")
            .expect("ack channel");

        // 推入半条 initialize(id=42)，确认它已被 turn 读分支收进行缓冲。
        let part1 = br#"{"jsonrpc":"2.0","id":42,"method":"initialize","par"#;
        consumed(reader.push(part1)).await;

        // 放行 turn → 正常收敛 end_turn（半行必须原样留在行缓冲里）。
        release.notify_one();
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
        assert_eq!(stop_reason, "end_turn");

        // 后半段到达：空闲主循环必须拼回完整帧并响应 id=42（旧实现在这
        // 一步丢半行、把后半行误报成 -32700）。
        consumed(reader.push(b"ams\":{}}\n")).await;
        let msg = next_json(&mut lines).await;
        assert_eq!(
            msg["id"].as_i64(),
            Some(42),
            "拆散的 initialize 必须拼回完整帧处理: {msg}"
        );
        assert_eq!(msg["result"]["protocolVersion"], PROTOCOL_VERSION);

        // 连接继续可用：再来一条完整消息。
        consumed(reader.push(&line_bytes(json!({
            "jsonrpc": "2.0", "id": 10, "method": "initialize", "params": {}
        }))))
        .await;
        let msg = next_json(&mut lines).await;
        assert_eq!(msg["id"], 10);

        reader.close();
        drop(lines);
        timeout(Duration::from_secs(10), server_task)
            .await
            .expect("server did not exit")
            .expect("join")
            .expect("loop");
    }

    /// 回归：turn 期间的 stdin 读取错误不能被当成 EOF 静默吞掉（旧实现
    /// `read.unwrap_or(0) == 0` 一律按宿主消失处理）。新实现：停读 + 取消
    /// turn，收敛后对 prompt 回 -32603「stdin read failed」。
    #[tokio::test]
    async fn stdin_read_error_mid_turn_is_reported_not_swallowed() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (_server_read, mut server_write) = tokio::io::split(server);
        let (client_read, _client_write) = tokio::io::split(client);
        let mut lines = BufReader::new(client_read).lines();
        let reader = FedReader::new();
        let (ack_tx, mut ack_rx) = mpsc::unbounded_channel();
        let deps = AcpDeps {
            provider: Arc::new(HandoffProvider { ack_tx }),
            ..test_deps()
        };
        let server_reader = reader.clone();
        let server_task =
            tokio::spawn(async move { run_loop(server_reader, &mut server_write, deps).await });

        fed_setup(&reader, &mut lines, "slow").await;
        // turn 已停在 provider.stream() 的握手点（取消观察不到）。
        timeout(Duration::from_secs(5), ack_rx.recv())
            .await
            .expect("turn 未启动")
            .expect("ack channel");

        // 注入一次读取错误。
        reader.fail_next_read(std::io::Error::other("injected read failure"));

        // prompt 响应必须是 -32603 错误，而不是伪造的 stopReason=cancelled。
        let msg = next_json(&mut lines).await;
        assert_eq!(msg["id"], 3, "unexpected message: {msg}");
        assert_eq!(
            msg["error"]["code"], -32603,
            "读取错误必须按 -32603 上报: {msg}"
        );
        assert!(
            msg["error"]["message"]
                .as_str()
                .unwrap_or_default()
                .contains("stdin read failed"),
            "错误信息应说明是读取失败: {msg}"
        );

        // 封口后服务端随 EOF 正常退出。
        reader.close();
        drop(lines);
        timeout(Duration::from_secs(10), server_task)
            .await
            .expect("server did not exit")
            .expect("join")
            .expect("loop");
    }

    /// 回归：空闲主循环收到非法 UTF-8 行按 JSON-RPC 回 -32700 并继续服务；
    /// 旧实现 read_line 对非法 UTF-8 报 Err，被 `?` 传播后整个连接退出。
    #[tokio::test]
    async fn invalid_utf8_line_gets_parse_error_and_connection_survives() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (_server_read, mut server_write) = tokio::io::split(server);
        let (client_read, _client_write) = tokio::io::split(client);
        let mut lines = BufReader::new(client_read).lines();
        let reader = FedReader::new();
        let deps = test_deps();
        let server_reader = reader.clone();
        let server_task =
            tokio::spawn(async move { run_loop(server_reader, &mut server_write, deps).await });

        // 非法 UTF-8 行（0xFF 0xFE）→ -32700（id 为 null）。
        consumed(reader.push(&[0xFF_u8, 0xFE, b'\n'])).await;
        let msg = next_json(&mut lines).await;
        assert!(msg["id"].is_null(), "解析错误的响应 id 必须为 null: {msg}");
        assert_eq!(
            msg["error"]["code"], -32700,
            "非法 UTF-8 应回 -32700: {msg}"
        );

        // 连接仍然可用：合法请求照常响应。
        consumed(reader.push(&line_bytes(json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}
        }))))
        .await;
        let msg = next_json(&mut lines).await;
        assert_eq!(msg["id"], 1);
        assert_eq!(msg["result"]["protocolVersion"], PROTOCOL_VERSION);

        reader.close();
        drop(lines);
        timeout(Duration::from_secs(10), server_task)
            .await
            .expect("server did not exit")
            .expect("join")
            .expect("loop");
    }

    /// 回归：turn 期间的非法 UTF-8 行回 -32700 且不打断 turn。旧实现
    /// read_line 报 InvalidData 后被当成 EOF → 取消当前 turn。
    #[tokio::test]
    async fn invalid_utf8_mid_turn_gets_parse_error_and_turn_survives() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (_server_read, mut server_write) = tokio::io::split(server);
        let (client_read, _client_write) = tokio::io::split(client);
        let mut lines = BufReader::new(client_read).lines();
        let reader = FedReader::new();
        let deps = AcpDeps {
            provider: Arc::new(SlowEchoProvider),
            ..test_deps()
        };
        let server_reader = reader.clone();
        let server_task =
            tokio::spawn(async move { run_loop(server_reader, &mut server_write, deps).await });

        fed_setup(&reader, &mut lines, "keep going").await;
        loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update")
                && msg["params"]["update"]["sessionUpdate"] == "agent_message_chunk"
            {
                break;
            }
        }

        consumed(reader.push(&[0xFF_u8, b'\n'])).await;

        let mut saw_parse_error = false;
        let stop_reason = loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update") {
                continue;
            }
            if msg.get("error").is_some() {
                assert!(msg["id"].is_null(), "解析错误的响应 id 必须为 null: {msg}");
                assert_eq!(
                    msg["error"]["code"], -32700,
                    "非法 UTF-8 应回 -32700: {msg}"
                );
                saw_parse_error = true;
                continue;
            }
            assert_eq!(msg["id"], 3, "unexpected message: {msg}");
            break msg["result"]["stopReason"]
                .as_str()
                .unwrap_or_default()
                .to_string();
        };
        assert!(saw_parse_error, "turn 期间的非法 UTF-8 必须回 -32700");
        assert_eq!(stop_reason, "end_turn", "非法 UTF-8 行不得打断 turn");

        reader.close();
        drop(lines);
        timeout(Duration::from_secs(10), server_task)
            .await
            .expect("server did not exit")
            .expect("join")
            .expect("loop");
    }

    #[tokio::test]
    async fn session_modes_switch_plan_build_and_reject_unknown() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (server_read, mut server_write) = tokio::io::split(server);
        let deps = test_deps();
        let server_task = tokio::spawn(async move {
            run_loop(BufReader::new(server_read), &mut server_write, deps).await
        });
        let (client_read, mut client_write) = tokio::io::split(client);
        let mut lines = BufReader::new(client_read).lines();

        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        )
        .await;
        assert_eq!(next_response(&mut lines).await["id"], 1);
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":".","mcpServers":[]}}),
        )
        .await;
        let created = next_response(&mut lines).await;
        let session_id = created["result"]["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string();
        assert!(
            session_id.starts_with(ACP_SESSION_PREFIX),
            "ACP 会话 id 必须带前缀，避免与其他入口会话混用: {session_id}"
        );
        let modes = &created["result"]["modes"];
        assert_eq!(modes["currentModeId"], MODE_BUILD);
        let ids: Vec<&str> = modes["availableModes"]
            .as_array()
            .expect("availableModes")
            .iter()
            .filter_map(|m| m["id"].as_str())
            .collect();
        assert_eq!(ids, vec![MODE_PLAN, MODE_BUILD]);

        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":3,"method":"session/set_mode","params":{
                "sessionId": session_id, "modeId": MODE_PLAN
            }}),
        )
        .await;
        let mut saw_mode_update = false;
        let response = loop {
            let msg = next_json(&mut lines).await;
            if msg.get("method").and_then(Value::as_str) == Some("session/update") {
                if msg["params"]["update"]["sessionUpdate"] == "current_mode_update" {
                    assert_eq!(msg["params"]["update"]["currentModeId"], MODE_PLAN);
                    saw_mode_update = true;
                }
                continue;
            }
            break msg;
        };
        assert_eq!(response["id"], 3);
        assert!(
            response.get("error").is_none(),
            "set_mode 应成功: {response}"
        );
        assert!(saw_mode_update, "set_mode 后应发 current_mode_update 通知");

        // 未暴露的 yolo/未知模式必须 fail-closed 拒绝。
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":4,"method":"session/set_mode","params":{
                "sessionId": session_id, "modeId": "yolo"
            }}),
        )
        .await;
        let rejected = next_response(&mut lines).await;
        assert_eq!(rejected["id"], 4);
        assert_eq!(rejected["error"]["code"], -32602);

        drop(client_write);
        drop(lines);
        timeout(Duration::from_secs(10), server_task)
            .await
            .expect("server did not exit")
            .expect("join")
            .expect("loop");
    }

    #[tokio::test]
    async fn session_model_switch_list_delete_and_load_restores_history() {
        let models = Arc::new(Mutex::new(Vec::new()));
        let transcripts = Arc::new(Mutex::new(Vec::new()));
        let provider: Arc<dyn Provider> = Arc::new(CaptureProvider {
            models: Arc::clone(&models),
            transcripts: Arc::clone(&transcripts),
        });
        let deps = AcpDeps {
            provider,
            ..test_deps()
        };
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (server_read, mut server_write) = tokio::io::split(server);
        let server_task = tokio::spawn(async move {
            run_loop(BufReader::new(server_read), &mut server_write, deps).await
        });
        let (client_read, mut client_write) = tokio::io::split(client);
        let mut lines = BufReader::new(client_read).lines();

        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        )
        .await;
        assert_eq!(next_response(&mut lines).await["id"], 1);

        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":".","mcpServers":[]}}),
        )
        .await;
        let created = next_response(&mut lines).await;
        let session_id = created["result"]["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string();
        assert_eq!(created["result"]["configOptions"][0]["id"], "model");
        assert_eq!(created["result"]["configOptions"][0]["type"], "select");

        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":3,"method":"session/set_model","params":{
                "sessionId": session_id, "modelId": "model-a"
            }}),
        )
        .await;
        let model_resp = next_response(&mut lines).await;
        assert_eq!(model_resp["id"], 3);
        assert!(model_resp.get("error").is_none(), "{model_resp}");
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{
                "sessionId": session_id,
                "prompt": [{"type":"text","text":"first prompt"}]
            }}),
        )
        .await;
        assert_eq!(
            next_response(&mut lines).await["result"]["stopReason"],
            "end_turn"
        );

        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":5,"method":"session/set_config_option","params":{
                "sessionId": session_id, "configId": "model", "value": "model-b"
            }}),
        )
        .await;
        let cfg_resp = next_response(&mut lines).await;
        assert_eq!(cfg_resp["id"], 5);
        assert!(cfg_resp.get("error").is_none(), "{cfg_resp}");
        assert_eq!(
            cfg_resp["result"]["configOptions"][0]["currentValue"], "model-b",
            "set_config_option 必须回更新后的 configOptions: {cfg_resp}"
        );
        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":6,"method":"session/prompt","params":{
                "sessionId": session_id,
                "prompt": [{"type":"text","text":"second prompt"}]
            }}),
        )
        .await;
        assert_eq!(
            next_response(&mut lines).await["result"]["stopReason"],
            "end_turn"
        );

        let captured_models = models.lock().unwrap().clone();
        assert_eq!(
            captured_models,
            vec![Some("model-a".to_string()), Some("model-b".to_string())]
        );

        // 等 batcher 落盘，再验证 list 能看到该会话。
        let sid_for_wait = session_id.clone();
        timeout(Duration::from_secs(5), async {
            loop {
                let id = sid_for_wait.clone();
                let msgs = tokio::task::spawn_blocking(move || {
                    dtcloud_code_core::session_store::load_session(&id)
                })
                .await
                .expect("load task")
                .expect("load");
                if !msgs.is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("prompt should persist");

        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":7,"method":"session/list","params":{}}),
        )
        .await;
        let listed = next_response(&mut lines).await;
        let has_session = listed["result"]["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .any(|s| s["sessionId"] == session_id);
        assert!(has_session, "session/list 应包含刚创建的会话: {listed}");

        // 关掉首个服务进程，模拟 Orca 重启后用 session/load 复活历史。
        drop(client_write);
        drop(lines);
        timeout(Duration::from_secs(10), server_task)
            .await
            .expect("server did not exit")
            .expect("join")
            .expect("loop");

        let provider2: Arc<dyn Provider> = Arc::new(CaptureProvider {
            models: Arc::clone(&models),
            transcripts: Arc::clone(&transcripts),
        });
        let deps2 = AcpDeps {
            provider: provider2,
            ..test_deps()
        };
        let (client2, server2) = tokio::io::duplex(64 * 1024);
        let (server2_read, mut server2_write) = tokio::io::split(server2);
        let server2_task = tokio::spawn(async move {
            run_loop(BufReader::new(server2_read), &mut server2_write, deps2).await
        });
        let (client2_read, mut client2_write) = tokio::io::split(client2);
        let mut lines2 = BufReader::new(client2_read).lines();

        send_line(
            &mut client2_write,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        )
        .await;
        assert_eq!(next_response(&mut lines2).await["id"], 1);
        send_line(
            &mut client2_write,
            json!({"jsonrpc":"2.0","id":2,"method":"session/load","params":{
                "sessionId": session_id, "cwd": ".", "mcpServers": []
            }}),
        )
        .await;
        let loaded = next_response(&mut lines2).await;
        assert_eq!(loaded["id"], 2);
        assert!(
            loaded.get("error").is_none(),
            "session/load 应成功: {loaded}"
        );
        assert_eq!(loaded["result"]["modes"]["currentModeId"], MODE_BUILD);

        send_line(
            &mut client2_write,
            json!({"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{
                "sessionId": session_id,
                "prompt": [{"type":"text","text":"after reload"}]
            }}),
        )
        .await;
        assert_eq!(
            next_response(&mut lines2).await["result"]["stopReason"],
            "end_turn"
        );
        let last_transcript = transcripts
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("captured transcript");
        assert!(
            last_transcript.iter().any(|m| m.contains("first prompt")),
            "session/load 后必须恢复历史消息: {last_transcript:?}"
        );

        send_line(
            &mut client2_write,
            json!({"jsonrpc":"2.0","id":4,"method":"session/delete","params":{
                "sessionId": session_id
            }}),
        )
        .await;
        let deleted = next_response(&mut lines2).await;
        assert_eq!(deleted["id"], 4);
        assert!(deleted.get("error").is_none(), "{deleted}");
        send_line(
            &mut client2_write,
            json!({"jsonrpc":"2.0","id":5,"method":"session/list","params":{}}),
        )
        .await;
        let listed_after = next_response(&mut lines2).await;
        assert!(
            !listed_after["result"]["sessions"]
                .as_array()
                .expect("sessions")
                .iter()
                .any(|s| s["sessionId"] == session_id),
            "session/delete 后不应再列出: {listed_after}"
        );

        // 已删除/未知会话 load → -32602。
        send_line(
            &mut client2_write,
            json!({"jsonrpc":"2.0","id":6,"method":"session/load","params":{
                "sessionId": session_id, "cwd": ".", "mcpServers": []
            }}),
        )
        .await;
        let unknown = next_response(&mut lines2).await;
        assert_eq!(unknown["error"]["code"], -32602);

        drop(client2_write);
        drop(lines2);
        timeout(Duration::from_secs(10), server2_task)
            .await
            .expect("server2 did not exit")
            .expect("join")
            .expect("loop");
    }

    #[tokio::test]
    async fn session_list_load_delete_only_touch_acp_sessions() {
        // 非 ACP 前缀的会话（TUI/WebUI 等）不能被宿主 list/load/delete 触及。
        let foreign_id = dtcloud_code_core::session_store::new_session_id();
        assert!(!foreign_id.starts_with(ACP_SESSION_PREFIX));
        let foreign_msg = dtcloud_code_core::message::Message::user("foreign session data");
        let append_id = foreign_id.clone();
        tokio::task::spawn_blocking(move || {
            dtcloud_code_core::session_store::append_message(&append_id, &foreign_msg)
        })
        .await
        .expect("append task")
        .expect("append foreign session");

        let (client, server) = tokio::io::duplex(64 * 1024);
        let (server_read, mut server_write) = tokio::io::split(server);
        let deps = test_deps();
        let server_task = tokio::spawn(async move {
            run_loop(BufReader::new(server_read), &mut server_write, deps).await
        });
        let (client_read, mut client_write) = tokio::io::split(client);
        let mut lines = BufReader::new(client_read).lines();

        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        )
        .await;
        assert_eq!(next_response(&mut lines).await["id"], 1);

        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":2,"method":"session/list","params":{}}),
        )
        .await;
        let listed = next_response(&mut lines).await;
        assert!(
            !listed["result"]["sessions"]
                .as_array()
                .expect("sessions")
                .iter()
                .any(|s| s["sessionId"] == foreign_id),
            "session/list 不得泄露非 ACP 会话: {listed}"
        );

        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":3,"method":"session/load","params":{
                "sessionId": foreign_id, "cwd": ".", "mcpServers": []
            }}),
        )
        .await;
        let load_err = next_response(&mut lines).await;
        assert_eq!(load_err["error"]["code"], -32602);

        send_line(
            &mut client_write,
            json!({"jsonrpc":"2.0","id":4,"method":"session/delete","params":{
                "sessionId": foreign_id
            }}),
        )
        .await;
        let delete_err = next_response(&mut lines).await;
        assert_eq!(delete_err["error"]["code"], -32602);

        let check_id = foreign_id.clone();
        let remaining = tokio::task::spawn_blocking(move || {
            dtcloud_code_core::session_store::load_session(&check_id)
        })
        .await
        .expect("load task")
        .expect("load foreign");
        assert!(
            !remaining.is_empty(),
            "非 ACP 会话不得被 session/delete 删除"
        );

        drop(client_write);
        drop(lines);
        timeout(Duration::from_secs(10), server_task)
            .await
            .expect("server did not exit")
            .expect("join")
            .expect("loop");

        // 清理测试造的外来会话，避免污染共享测试库。
        let clean_id = foreign_id;
        let _ = tokio::task::spawn_blocking(move || {
            dtcloud_code_core::session_store::delete_session(&clean_id)
        })
        .await;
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
        assert_eq!(init["agentCapabilities"]["loadSession"], true);
        for cap in ["list", "delete", "resume"] {
            assert!(
                init["agentCapabilities"]["sessionCapabilities"][cap].is_object(),
                "sessionCapabilities.{cap} 必须声明为对象"
            );
        }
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

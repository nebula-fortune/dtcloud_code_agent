//! NestedCallGuard：codemode 嵌套调用的宿主侧安全闸（依赖倒置缝）。
//!
//! `tool-codemode` 依赖 core，core 不能反向依赖它——与 FileSandbox /
//! NetworkSandbox 同款「trait 定义在 core、实现方持有具体类型、经句柄
//! 注入」模式。装配层把 [`crate::agent` 里 Agent::nested_guard()] 的产物
//! 经 `CodeModeHandle::set_nested_guard` 注入 codemode 后，嵌套调用在
//! gate 之前补上 dispatch 同源的 file/network sandbox 检查，并在
//! gate.check 期间持有 `Agent::approval_lock`（交互审批不并发弹窗）。

/// 审批串行化槽的守卫句柄：持有期间，同 agent 的下一次交互审批在
/// `approval_lock` 上排队而非交错弹窗。marker trait——实现方只负责包装
/// 具体的锁守卫（如 `OwnedMutexGuard<()>`），无自身行为。
pub trait NestedApprovalGuard: Send {}

/// codemode 嵌套调用的宿主侧防线。
#[async_trait::async_trait]
pub trait NestedCallGuard: Send + Sync {
    /// file/network 沙箱检查（失败即拒绝嵌套调用）。`Err` 文本由
    /// codemode 以 `sandbox denied: {e}` 前缀回给脚本，实现方给出的
    /// reason 必须可直接向模型解释。
    async fn precheck(
        &self,
        tool_name: &str,
        read_only: bool,
        args: &serde_json::Value,
    ) -> std::result::Result<(), String>;

    /// 审批串行化槽：实现方持有 `Agent::approval_lock`；run_nested 在
    /// gate.check 期间持有返回的守卫（交互审批不并发弹窗）。
    async fn approval_guard(&self) -> Box<dyn NestedApprovalGuard>;
}

use crate::agent::Agent;
use crate::network::NetworkSandbox;
use crate::sandbox::FileSandbox;

/// [`Agent`](crate::agent::Agent) 侧的宿主防线实现：持有 agent 的
/// file/network 沙箱与 approval_lock，把 dispatch 同源的检查逻辑带给
/// codemode 嵌套调用（Batch 7.1 切片 3a）。（FileSandbox/NetworkSandbox
/// 未实现 Debug，故不做 derive。）
#[derive(Clone)]
pub(crate) struct AgentNestedCallGuard {
    file: Option<std::sync::Arc<dyn FileSandbox>>,
    network: Option<std::sync::Arc<dyn NetworkSandbox>>,
    approval_lock: std::sync::Arc<tokio::sync::Mutex<()>>,
}

// 守卫包装只为持锁与 Drop——字段本身无需读取，allow 压死代码告警。
#[allow(dead_code)]
struct OwnedApprovalGuard(tokio::sync::OwnedMutexGuard<()>);

impl NestedApprovalGuard for OwnedApprovalGuard {}

#[async_trait::async_trait]
impl NestedCallGuard for AgentNestedCallGuard {
    async fn precheck(
        &self,
        tool_name: &str,
        read_only: bool,
        args: &serde_json::Value,
    ) -> std::result::Result<(), String> {
        // 与 dispatch 同源的 file/network 检查（切片 3a 提取的共享自由
        // 函数）；None 沙箱跳过（无沙箱=不设防，保持兼容）。
        if let Some(network) = &self.network {
            crate::network::check_tool_egress(network.as_ref(), tool_name, args)
                .map_err(|e| e.to_string())?;
        }
        if let Some(file) = &self.file {
            crate::sandbox::check_tool_paths(file.as_ref(), read_only, args)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    async fn approval_guard(&self) -> Box<dyn NestedApprovalGuard> {
        let guard = std::sync::Arc::clone(&self.approval_lock)
            .lock_owned()
            .await;
        Box::new(OwnedApprovalGuard(guard))
    }
}

impl Agent {
    /// codemode 嵌套调用的宿主防线：以当前 agent 的沙箱与 approval_lock
    /// 为准（切片 3a）。`/mode` 热切重建 agent 后需重新注入（已知限制，
    /// RFC 3c 处理）。
    pub fn nested_guard_context(&self) -> Option<std::sync::Arc<dyn NestedCallGuard>> {
        Some(std::sync::Arc::new(AgentNestedCallGuard {
            file: self.sandbox.clone(),
            network: self.network_sandbox.clone(),
            approval_lock: std::sync::Arc::clone(&self.approval_lock),
        }))
    }
}

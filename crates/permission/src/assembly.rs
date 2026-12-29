//! Agent 装配的公共 builder：权限 gate、文件沙箱、网络沙箱。
//!
//! 原本只住在 CLI（`crates/cli/src/commands/builders.rs`），Desktop 接入
//! 权限门时（Batch 15.0c）无法跨 crate 引用 CLI 私有模块，于是上移到
//! `permission`——它同时看得到 `config`（读 `[permissions]` / `[sandbox]` /
//! `[network]` 段）与 `core`（实现 `PermissionGate` / `FileSandbox` /
//! `NetworkSandbox` trait），是唯一无环的家。CLI 侧的同名函数改为薄委托，
//! 各入口的调用点不受影响。
//!
//! 语义约定（与 CLI 时代逐字一致）：
//! - gate 是**非交互**的（`Gate::new`，无 approver）：Ask 一律 fail-closed。
//!   TUI 这类有交互 approver 的入口用 `gate_override` 带自己的 gate。
//! - 文件沙箱永远返回 `Some`（"always wire something"：read-only 模式也要
//!   保住 workspace root 供路径归一化），网络沙箱同理。
//! - 模式默认值：`SandboxMode::default()` = WorkspaceWrite、
//!   `ApprovalPolicy::default()` = Untrusted（非交互即拒绝写）——serve /
//!   Desktop 的新会话都是这个基线，放开要走 `[permissions]` 配置。

use crate::{resolve_dual_modes, Gate, NetworkMode, NetworkPolicy, Sandbox, WritableRoot};
use dtcloud_code_config::Config;
use std::sync::Arc;

/// Build the non-interactive permission gate from `[permissions]` config +
/// the active approval policy / sandbox mode.
///
/// `--yolo`（或 danger-full-access + never）跳过 gate 直接返回 `None`——
/// 原始访问是调用方显式选择的；其余情况 Ask 一律 fail-closed（无 approver）。
#[must_use]
pub fn build_permission_gate(
    config: &Config,
    yolo: bool,
    approval_policy: crate::ApprovalPolicy,
    sandbox_mode: crate::SandboxMode,
) -> Option<Arc<dyn dtcloud_code_core::agent::PermissionGate>> {
    // --yolo / danger-full-access + never: skip the gate entirely (raw access).
    if yolo
        || (matches!(sandbox_mode, crate::SandboxMode::DangerFullAccess)
            && matches!(approval_policy, crate::ApprovalPolicy::Never))
    {
        return None;
    }
    // Use the approval policy's dual-axis breakdown (Tier 5A: Auto Edit =
    // edit auto + command ask), letting `[permissions].edit_mode` /
    // `.command_mode` config override either axis. The policy layer still
    // honours the explicit deny/allow/ask lists from config.
    let (mode, edit_mode, bash_mode) = resolve_dual_modes(
        approval_policy,
        &config.permissions.edit_mode,
        &config.permissions.command_mode,
    );
    let policy = crate::policy_from_config_dual(
        mode,
        edit_mode,
        bash_mode,
        &config.permissions.deny,
        &config.permissions.allow,
        &config.permissions.ask,
    );
    // Non-interactive (run): no approver → Ask fails closed.
    Some(Arc::new(Gate::new(policy)))
}

/// Build a file sandbox from the `[sandbox]` config section + the active mode.
///
/// `read-only` mode still builds a sandbox (to keep the workspace root for
/// path normalisation) but every write is blocked at check time. `danger-full-access`
/// builds a sandbox that short-circuits to Ok on every write.
#[must_use]
pub fn build_sandbox(
    config: &Config,
    mode: crate::SandboxMode,
) -> Option<Arc<dyn dtcloud_code_core::sandbox::FileSandbox>> {
    build_sandbox_with_extras(config, mode, &[])
}

/// Like [`build_sandbox`] but merges extra runtime-added writable
/// directories into the sandbox's `allow_write` list. Used by the
/// `/add-dir` slash command: each added dir is canonicalised and
/// deduped against the config-provided `allow_write` before being
/// passed in, so the resulting sandbox accepts writes to the workspace
/// root, the config extras, and the runtime extras alike.
///
/// The same `mode` preset applies to all roots — `/add-dir` does not
/// change the access preset, only the set of writable paths. A subsequent
/// `/mode` switch must re-call this with the new mode + accumulated
/// extras to preserve the added directories across preset changes.
#[must_use]
pub fn build_sandbox_with_extras(
    config: &Config,
    mode: crate::SandboxMode,
    runtime_extras: &[std::path::PathBuf],
) -> Option<Arc<dyn dtcloud_code_core::sandbox::FileSandbox>> {
    let sb = &config.sandbox;
    // Combine config-level allow_write with runtime extras, as canonicalised
    // strings. Sandbox::from_config normalises each entry (canonicalize-or-
    // lexical-normalise), so feed it raw strings. Dedupe at the string level
    // — the normaliser is idempotent on already-canonical absolute paths.
    let mut combined: Vec<String> = sb.allow_write.clone();
    for p in runtime_extras {
        let s = p.display().to_string();
        if !combined.iter().any(|c| c == &s) {
            combined.push(s);
        }
    }
    let sandbox = Sandbox::from_config(
        &sb.workspace_root,
        &combined,
        &sb.forbid_read,
        &sb.read_only_paths,
    )
    .with_mode(mode)
    .with_deny_paths(sb.deny_paths.iter().map(std::path::PathBuf::from).collect())
    .with_writable_roots(
        sb.writable_roots
            .iter()
            .map(|r| {
                WritableRoot::new(
                    std::path::PathBuf::from(&r.root),
                    r.read_only_subpaths
                        .iter()
                        .map(std::path::PathBuf::from)
                        .collect(),
                )
            })
            .collect(),
    );
    Some(Arc::new(sandbox))
}

/// Build a network egress sandbox from the `[network]` config section + the
/// active file-sandbox mode. When `[network].mode` is empty, the network mode
/// is derived from the file-sandbox mode (`read-only` → disabled, otherwise
/// enabled) so `/mode plan` disables egress without an explicit `[network]`
/// section. Returning `Some` always (a default `Enabled` policy is a no-op
/// that preserves the pre-network-sandbox behavior), matching
/// [`build_sandbox`]'s "always wire something" contract.
#[must_use]
pub fn build_network_sandbox(
    config: &Config,
    sandbox_mode: crate::SandboxMode,
) -> Option<Arc<dyn dtcloud_code_core::network::NetworkSandbox>> {
    let nc = &config.network;
    let default_mode = NetworkMode::for_sandbox_mode(sandbox_mode);
    let policy = NetworkPolicy::from_config(
        &nc.mode,
        default_mode,
        &nc.allowed_schemes,
        &nc.allowed_hosts,
        &nc.denied_hosts,
    );
    Some(Arc::new(policy))
}

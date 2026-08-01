//! Agent 装配 builder：webhooks / 权限 Gate / 文件沙箱 / 网络沙箱
//! （从 `commands/mod.rs` 拆出）。

/// Extract webhook URLs from config for agent notification.
pub fn build_webhooks(config: &dtcloud_code_config::Config) -> Vec<String> {
    config
        .webhooks
        .webhooks
        .iter()
        .map(|w| w.url.clone())
        .collect()
}

/// Build a permission gate from config.
/// `run` is non-interactive: an `ask` policy DENIES (previously it silently
/// allowed, defeating the whole permission layer). Use `chat` for prompts.
pub(crate) fn build_permission_gate(
    config: &dtcloud_code_config::Config,
    yolo: bool,
    approval_policy: dtcloud_code_permission::ApprovalPolicy,
    sandbox_mode: dtcloud_code_permission::SandboxMode,
) -> Option<std::sync::Arc<dyn dtcloud_code_core::agent::PermissionGate>> {
    // --yolo / danger-full-access + never: skip the gate entirely (raw access).
    if yolo
        || (matches!(
            sandbox_mode,
            dtcloud_code_permission::SandboxMode::DangerFullAccess
        ) && matches!(
            approval_policy,
            dtcloud_code_permission::ApprovalPolicy::Never
        ))
    {
        return None;
    }
    // Use the approval policy's dual-axis breakdown (Tier 5A: Auto Edit =
    // edit auto + command ask), letting `[permissions].edit_mode` /
    // `.command_mode` config override either axis. The policy layer still
    // honours the explicit deny/allow/ask lists from config.
    let (mode, edit_mode, bash_mode) = dtcloud_code_permission::resolve_dual_modes(
        approval_policy,
        &config.permissions.edit_mode,
        &config.permissions.command_mode,
    );
    let policy = dtcloud_code_permission::policy_from_config_dual(
        mode,
        edit_mode,
        bash_mode,
        &config.permissions.deny,
        &config.permissions.allow,
        &config.permissions.ask,
    );
    // Non-interactive (run): no approver → Ask fails closed.
    Some(std::sync::Arc::new(dtcloud_code_permission::Gate::new(
        policy,
    )))
}

/// Build a file sandbox from the `[sandbox]` config section + the active mode.
///
/// `read-only` mode still builds a sandbox (to keep the workspace root for
/// path normalisation) but every write is blocked at check time. `danger-full-access`
/// builds a sandbox that short-circuits to Ok on every write.
pub fn build_sandbox(
    config: &dtcloud_code_config::Config,
    mode: dtcloud_code_permission::SandboxMode,
) -> Option<std::sync::Arc<dyn dtcloud_code_core::sandbox::FileSandbox>> {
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
pub fn build_sandbox_with_extras(
    config: &dtcloud_code_config::Config,
    mode: dtcloud_code_permission::SandboxMode,
    runtime_extras: &[std::path::PathBuf],
) -> Option<std::sync::Arc<dyn dtcloud_code_core::sandbox::FileSandbox>> {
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
    let sandbox = dtcloud_code_permission::Sandbox::from_config(
        &sb.workspace_root,
        &combined,
        &sb.forbid_read,
        &sb.read_only_paths,
    )
    .with_mode(mode)
    .with_deny_paths(
        sb.deny_paths
            .iter()
            .map(std::path::PathBuf::from)
            .collect(),
    )
    .with_writable_roots(
        sb.writable_roots
            .iter()
            .map(|r| {
                dtcloud_code_permission::WritableRoot::new(
                    std::path::PathBuf::from(&r.root),
                    r.read_only_subpaths
                        .iter()
                        .map(std::path::PathBuf::from)
                        .collect(),
                )
            })
            .collect(),
    );
    Some(std::sync::Arc::new(sandbox))
}

/// Build a network egress sandbox from the `[network]` config section + the
/// active file-sandbox mode. When `[network].mode` is empty, the network mode
/// is derived from the file-sandbox mode (`read-only` → disabled, otherwise
/// enabled) so `/mode plan` disables egress without an explicit `[network]`
/// section. Returning `Some` always (a default `Enabled` policy is a no-op
/// that preserves the pre-network-sandbox behavior), matching
/// [`build_sandbox`]'s "always wire something" contract.
pub fn build_network_sandbox(
    config: &dtcloud_code_config::Config,
    sandbox_mode: dtcloud_code_permission::SandboxMode,
) -> Option<std::sync::Arc<dyn dtcloud_code_core::network::NetworkSandbox>> {
    let nc = &config.network;
    let default_mode = dtcloud_code_permission::NetworkMode::for_sandbox_mode(sandbox_mode);
    let policy = dtcloud_code_permission::NetworkPolicy::from_config(
        &nc.mode,
        default_mode,
        &nc.allowed_schemes,
        &nc.allowed_hosts,
        &nc.denied_hosts,
    );
    Some(std::sync::Arc::new(policy))
}

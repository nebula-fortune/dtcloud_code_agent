//! File-sandbox abstraction (dependency-inversion seam).
//!
//! `Agent` lives in `core`, the concrete `Sandbox` lives in `permission`, and
//! `permission` depends on `core` — so `core` cannot name the concrete type.
//! Mirroring the existing `PermissionGate = Box<dyn Fn>` pattern, we define a
//! trait here that the concrete `Sandbox` implements; the agent holds an
//! `Option<Arc<dyn FileSandbox>>` and checks every file-touching tool against
//! it before dispatching.

use std::path::Path;

use crate::error::{CoreError, Result};

/// A file-access sandbox: decides whether a path may be read or written.
///
/// Implementations live outside `core` (e.g. `dtcloud_code_permission::Sandbox`)
/// and are injected via `Agent::with_sandbox`. Both methods return `Ok(())` when
/// the access is permitted and `Err(reason)` when it must be blocked; the agent
/// surfaces the reason to the model as a `ToolError`.
pub trait FileSandbox: Send + Sync {
    /// Check whether a path may be written.
    fn check_write(&self, path: &Path) -> std::result::Result<(), String>;

    /// Check whether a path may be read.
    fn check_read(&self, path: &Path) -> std::result::Result<(), String>;

    /// Whether this sandbox is in plan (read-only) mode — the agent uses this
    /// to refuse sub-agent spawns under plan mode (对标 OpenCode `task.general:
    /// deny` in plan agent's Ruleset). Default `false`; the concrete `Sandbox`
    /// overrides it when `mode == ReadOnly`.
    fn is_plan_mode(&self) -> bool {
        false
    }

    /// Whether a sub-agent of the given role may be spawned under this sandbox.
    /// 对标 OpenCode plan-mode workflow Phase 1,which **forces** the `explore`
    /// subagent to survey the codebase read-only,while still denying other
    /// roles (`general`/`scout`/`reviewer`) that touch files.档A 全拒子代理过严,
    ///档B 放行只读 explore role对标 OpenCode Phase 1,其余 role 仍拒。
    ///
    /// Default `false` (no sub-agent under plan mode);the concrete `Sandbox`
    /// overrides it when `mode == ReadOnly` to permit `"explore"` only.
    fn allow_subagent_role(&self, _role: &str) -> bool {
        false
    }
}

/// dispatch 与 codemode 嵌套调用共用的路径检查：按内置/codegraph 工具实
/// 际使用的路径参数名（`path`/`file_path`/`file`/`source`/`destination`）
/// 收集路径，只读工具走 `check_read`、写工具走 `check_write`，返回首个
/// 拒绝。函数体自 `Agent::check_sandbox` 原样提取（行为不变），两条调
/// 用链必须同源——嵌套调用不 Carry 私有副本（RFC batch7 §4.2）。
pub(crate) fn check_tool_paths(
    sandbox: &dyn FileSandbox,
    read_only: bool,
    args: &serde_json::Value,
) -> Result<()> {
    // Collect the path-like values this tool call references. The built-in
    // and codegraph tools name the path argument inconsistently, so we
    // gather from all known keys; most calls will reference just one.
    // 值可以是字符串，也可以是字符串数组（RFC batch8 S5：多路径工具
    // 逐项过检查，任一项拒绝即拒绝整次调用）。
    const PATH_KEYS: [&str; 5] = ["path", "file_path", "file", "source", "destination"];

    let obj = match args.as_object() {
        Some(o) => o,
        None => return Ok(()),
    };

    for key in PATH_KEYS {
        let vals: Vec<&str> = match obj.get(key) {
            Some(serde_json::Value::String(v)) if !v.is_empty() => vec![v.as_str()],
            Some(serde_json::Value::Array(items)) => items
                .iter()
                .filter_map(|v| v.as_str())
                .filter(|v| !v.is_empty())
                .collect(),
            _ => continue,
        };
        for val in vals {
            let path = Path::new(val);
            let res = if read_only {
                sandbox.check_read(path)
            } else {
                sandbox.check_write(path)
            };
            if let Err(reason) = res {
                return Err(CoreError::ToolError(format!(
                    "Sandbox denied {}: {}",
                    path.display(),
                    reason
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 最小 mock：写入只拒含 `evil` 的路径（其余放行，以便验证逐项检查
    /// 不会在首个合法项上提前返回）；读取放行除黑名单外的路径。
    struct DenyWriteSandbox {
        read_blacklist: &'static [&'static str],
    }

    impl FileSandbox for DenyWriteSandbox {
        fn check_write(&self, path: &Path) -> std::result::Result<(), String> {
            if path.to_string_lossy().contains("evil") {
                Err("writes are off".to_string())
            } else {
                Ok(())
            }
        }
        fn check_read(&self, path: &Path) -> std::result::Result<(), String> {
            if self.read_blacklist.iter().any(|b| path.ends_with(b)) {
                Err("read blocked".to_string())
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn array_path_values_checked_itemwise_for_writes() {
        // S5 防回归：路径键为数组时逐项过 check_write，首项合法不掩盖后续拒绝。
        let sb = DenyWriteSandbox {
            read_blacklist: &[],
        };
        let args = serde_json::json!({
            "path": ["a/ok.txt", "b/evil.txt"],
        });
        let err = check_tool_paths(&sb, false, &args).unwrap_err();
        assert!(
            err.to_string().contains("Sandbox denied b/evil.txt"),
            "{err}"
        );
    }

    #[test]
    fn array_path_values_checked_itemwise_for_reads() {
        let sb = DenyWriteSandbox {
            read_blacklist: &["secret.txt"],
        };
        let args = serde_json::json!({
            "file_path": ["open.txt", "dir/secret.txt", "more.txt"],
        });
        let err = check_tool_paths(&sb, true, &args).unwrap_err();
        assert!(
            err.to_string().contains("Sandbox denied") && err.to_string().contains("secret.txt"),
            "{err}"
        );
    }

    #[test]
    fn array_path_values_all_allowed_passes() {
        let sb = DenyWriteSandbox {
            read_blacklist: &[],
        };
        let args = serde_json::json!({
            "path": ["a.txt", "b.txt"],
            "destination": ["c.txt"],
        });
        // 写全被拒；只读模式下全部放行。
        check_tool_paths(&sb, true, &args).unwrap();
    }

    #[test]
    fn array_with_empty_or_nonstring_items_ignores_them() {
        let sb = DenyWriteSandbox {
            read_blacklist: &[],
        };
        let args = serde_json::json!({
            "path": ["", 42, null, "fine.txt"],
        });
        check_tool_paths(&sb, true, &args).unwrap();
    }
}

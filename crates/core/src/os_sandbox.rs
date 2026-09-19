//! OS 级沙箱（一期：Linux landlock + seccomp）。
//!
//! 与 `crate::sandbox`（进程内路径 ACL）互补：那一层约束走工具层的读写，
//! 这一层约束 **bash 工具 spawn 的子进程**——fork 后 exec 前（pre_exec）应用
//! landlock 文件隔离与 seccomp 系统调用封禁，OS 强制、子进程无法绕过。
//!
//! 两段式设计（规避 fork 后 malloc 风险）：父进程 `prepare()` 创建 landlock
//! ruleset fd 并编译 seccomp BPF；子进程 pre_exec 只调 `apply()`（prctl +
//! landlock_restrict_self / seccomp 加载，几乎零分配）。
//!
//! 已知限制（一期）：
//! - landlock 是加法授权模型，无法在已授权子树内做减法——工作区存在保护基名
//!   （.git 等）时改为枚举根下一级子项逐个授权，此时 bash 在工作区根级新建
//!   文件受阻（进程内 write 工具不受影响）；
//! - deny_paths 的"禁读"无法在 OS 层表达（需要全盘枚举），仍由进程内 ACL 执行；
//! - 二期补 Windows restricted token，三期补网络隔离与凭据脱敏。

use std::path::PathBuf;

/// 与 permission::sandbox 的 PROTECTED_BASENAMES 保持同一语义（core 不能
/// 依赖 permission，方向相反，故自持一份清单；两侧同时改）。
pub const PROTECTED_BASENAMES: [&str; 6] =
    [".git", ".hg", ".svn", ".agents", ".codex", ".dtcloud-code"];

/// OS 沙箱档位（`[sandbox].os` 配置值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsSandboxMode {
    /// 不启用 OS 强制（默认）。
    Off,
    /// 子进程全盘只读。
    ReadOnly,
    /// 工作区 + 临时目录 + 额外可写根可写，其余只读；保护基名不可写。
    WorkspaceWrite,
}

impl OsSandboxMode {
    /// 解析 `[sandbox].os` 字符串；非法值 fail-closed 回落 Off 并由调用方
    /// 记录 warning（与 `resolve_dual_modes` 的容错风格一致）。
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "" | "off" | "none" | "full_access" => Some(Self::Off),
            "read_only" | "read-only" => Some(Self::ReadOnly),
            "workspace_write" | "workspace-write" => Some(Self::WorkspaceWrite),
            _ => None,
        }
    }
}

/// 一次 bash spawn 的 OS 沙箱策略（纯数据，Send+Sync，可跨线程/Arc 共享）。
#[derive(Debug, Clone)]
pub struct OsSandboxPolicy {
    pub mode: OsSandboxMode,
    /// 工作区根（写授权的主体）。
    pub workspace_root: PathBuf,
    /// 额外可写根（allow_write + writable_roots，canonicalize 后）。
    pub extra_writable: Vec<PathBuf>,
}

impl OsSandboxPolicy {
    /// 从 `[sandbox]` 配置构造；`os = "off"`（默认）返回 None。
    /// 非 Linux 平台也返回 None（一期仅 Linux 实装——共享同一份 config 的
    /// Windows 用户不应因此让所有 bash 调用失败）。
    /// 路径不做 canonicalize（fork 前的 prepare 阶段再规范化，丢失的条目
    /// 记 warning 后丢弃——沙箱宁可少授权也不放大）。
    pub fn from_config(config: &dtcloud_code_config::SandboxConfig) -> Option<Self> {
        #[cfg(not(target_os = "linux"))]
        {
            let _ = config;
            None
        }
        #[cfg(target_os = "linux")]
        {
            let mode = OsSandboxMode::parse(&config.os).unwrap_or(OsSandboxMode::Off);
            if mode == OsSandboxMode::Off {
                return None;
            }
            let workspace_root = if config.workspace_root.trim().is_empty() {
                std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
            } else {
                PathBuf::from(&config.workspace_root)
            };
            let extra_writable = config
                .allow_write
                .iter()
                .map(PathBuf::from)
                .chain(config.writable_roots.iter().map(|r| PathBuf::from(&r.root)))
                .collect();
            Some(Self {
                mode,
                workspace_root,
                extra_writable,
            })
        }
    }
}

/// 父进程侧创建好的沙箱句柄：landlock ruleset fd + 已编译的 seccomp BPF。
/// 在 `prepare()` 与子进程 `apply()` 之间传递。
///
/// landlock 的 `RulesetCreated::apply(self)` 是消费语义，而 pre_exec 闭包
/// 只能拿 `&self`——ruleset 存进 `Mutex<Option<..>>`，apply 时 take（每个
/// PreparedOsSandbox 只服务一次 spawn，二次 apply 视为编程错误）。
pub struct PreparedOsSandbox {
    #[cfg(target_os = "linux")]
    ruleset: std::sync::Mutex<Option<landlock::RulesetCreated>>,
    #[cfg(target_os = "linux")]
    filter_program: seccompiler::BpfProgram,
}

impl OsSandboxPolicy {
    /// 父进程侧准备（fork 前）：openat 路径、建 ruleset、编译 BPF。
    pub fn prepare(&self) -> Result<PreparedOsSandbox, String> {
        #[cfg(target_os = "linux")]
        {
            prepare_linux(self)
        }
        #[cfg(not(target_os = "linux"))]
        {
            // 一期仅 Linux 实装；其他平台显式报错（装配层据此决定是否硬失败）
            let _ = self;
            Err("OS 沙箱当前仅支持 Linux（Windows restricted token 为二期）".to_string())
        }
    }
}

impl PreparedOsSandbox {
    /// 子进程侧应用（pre_exec 中调用；只做 prctl/restrict_self/seccomp 加载，
    /// 避免多线程 fork 后的 malloc 死锁窗口）。
    pub fn apply(&self) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            let mut guard = self
                .ruleset
                .lock()
                .map_err(|_| "landlock ruleset 锁中毒".to_string())?;
            // take 消费语义：每个 PreparedOsSandbox 只服务一次 spawn。
            let ruleset = guard.take().ok_or_else(|| {
                "landlock ruleset 已被消费（PreparedOsSandbox 只能 apply 一次）".to_string()
            })?;
            ruleset
                .restrict_self()
                .map_err(|e| format!("landlock apply 失败: {e}"))?;
            seccompiler::apply_filter(&self.filter_program)
                .map_err(|e| format!("seccomp apply 失败: {e}"))?;
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err("OS 沙箱当前仅支持 Linux".to_string())
        }
    }
}

// ───────────────────────── Linux 实装 ─────────────────────────

/// seccomp 封禁的危险系统调用（ERRNO(EPERM) 而非 SIGSYS kill：失败可观测、
/// 命令优雅报错而不是子进程被杀）。跨命名空间/内核模块/调试器附加/提权类，
/// 与文件沙箱正交，任何档位（非 Off）启用时都生效。
#[cfg(target_os = "linux")]
const BLOCKED_SYSCALLS: [libc::c_long; 19] = [
    libc::SYS_mount,
    libc::SYS_umount2,
    libc::SYS_pivot_root,
    libc::SYS_ptrace,
    libc::SYS_init_module,
    libc::SYS_finit_module,
    libc::SYS_delete_module,
    libc::SYS_bpf,
    libc::SYS_userfaultfd,
    libc::SYS_perf_event_open,
    libc::SYS_keyctl,
    libc::SYS_add_key,
    libc::SYS_request_key,
    libc::SYS_reboot,
    libc::SYS_swapon,
    libc::SYS_swapoff,
    libc::SYS_setns,
    libc::SYS_unshare,
    libc::SYS_open_by_handle_at,
];

#[cfg(target_os = "linux")]
fn prepare_linux(policy: &OsSandboxPolicy) -> Result<PreparedOsSandbox, String> {
    // landlock 0.4：兼容性走 Compatible trait（0.3 的 TryCompat 已更名）。
    use landlock::{
        AccessFs, CompatLevel, Compatible, PathBeneath, PathFd, Ruleset, RulesetAttr,
        RulesetCreatedAttr, ABI,
    };
    use std::collections::BTreeMap;

    // BestEffort：内核/权限不支持的部分权利自动降级而不是整体失败
    // （如旧内核无 truncate 控制）。LSM 整体缺失时 create() 报错上抛。
    let read_access = AccessFs::from_read(ABI::V1);
    let write_access = AccessFs::from_write(ABI::V1);

    let mut ruleset = Ruleset::default()
        .handle_access(read_access)
        .map_err(|e| format!("landlock handle_access(read) 失败: {e}"))?
        .handle_access(write_access)
        .map_err(|e| format!("landlock handle_access(write) 失败: {e}"))?
        .set_compatibility(CompatLevel::BestEffort)
        .create()
        .map_err(|e| format!("landlock ruleset 创建失败（内核不支持？）: {e}"))?;

    // 全盘读 + 执行（deny_paths 的禁读由进程内 ACL 负责，见模块注释）。
    // add_rule 是 self-by-value 链式语义，必须接住返回值。
    let root_fd = PathFd::new("/").map_err(|e| format!("landlock 打开 / 失败: {e}"))?;
    ruleset = ruleset
        .add_rule(PathBeneath::new(root_fd, read_access))
        .map_err(|e| format!("landlock 授权 / 读失败: {e}"))?;

    if policy.mode == OsSandboxMode::WorkspaceWrite {
        for root in write_grant_roots(policy) {
            let fd = PathFd::new(&root).map_err(|e| format!("landlock 打开 {root:?} 失败: {e}"))?;
            ruleset = ruleset
                .add_rule(PathBeneath::new(fd, write_access))
                .map_err(|e| format!("landlock 授权 {root:?} 写失败: {e}"))?;
        }
    }
    // ReadOnly：不授予任何写权限 → 全盘写被默认拒绝

    // seccomp：syscall 号 → 空 Vec（空条件规则被禁止；空 Vec = 仅按号匹配，
    // 命中走 filter 的 match_action = ERRNO(EPERM)，其余 Allow）。
    let mut rules = BTreeMap::new();
    for nr in BLOCKED_SYSCALLS {
        rules.insert(nr, Vec::<seccompiler::SeccompRule>::new());
    }
    let target_arch = if cfg!(target_arch = "aarch64") {
        seccompiler::TargetArch::aarch64
    } else {
        seccompiler::TargetArch::x86_64
    };
    let filter = seccompiler::SeccompFilter::new(
        rules,
        // mismatch（未命中封禁表）= 放行；match（命中）= EPERM
        seccompiler::SeccompAction::Allow,
        seccompiler::SeccompAction::Errno(libc::EPERM as u32),
        target_arch,
    )
    .map_err(|e| format!("seccomp filter 编译失败: {e}"))?;
    let filter_program: seccompiler::BpfProgram = filter
        .try_into()
        .map_err(|e| format!("seccomp BPF 编译失败: {e}"))?;

    Ok(PreparedOsSandbox {
        ruleset: std::sync::Mutex::new(Some(ruleset)),
        filter_program,
    })
}

/// 计算写授权根集合：工作区（含保护基名规避）+ 额外可写根 + 临时目录。
/// 路径 canonicalize 失败（不存在）的条目静默丢弃——沙箱宁可少授权。
#[cfg(target_os = "linux")]
fn write_grant_roots(policy: &OsSandboxPolicy) -> Vec<PathBuf> {
    let mut roots = Vec::new();

    let workspace = policy.workspace_root.canonicalize().ok();
    if let Some(ws) = workspace {
        // 工作区根下存在保护基名时不能整树授权（landlock 无减法），
        // 改为枚举一级子项、跳过受保护者。已知代价：根级新建文件受阻。
        let has_protected = std::fs::read_dir(&ws)
            .map(|entries| {
                entries.filter_map(|e| e.ok()).any(|e| {
                    e.file_name()
                        .to_str()
                        .is_some_and(|n| PROTECTED_BASENAMES.contains(&n))
                })
            })
            .unwrap_or(false);
        if has_protected {
            if let Ok(entries) = std::fs::read_dir(&ws) {
                for entry in entries.flatten() {
                    let name_protected = entry
                        .file_name()
                        .to_str()
                        .is_some_and(|n| PROTECTED_BASENAMES.contains(&n));
                    if !name_protected {
                        roots.push(entry.path());
                    }
                }
            }
        } else {
            roots.push(ws);
        }
    }

    for extra in &policy.extra_writable {
        if let Ok(p) = extra.canonicalize() {
            roots.push(p);
        }
    }

    // 临时目录：绝大多数构建/脚本工具都依赖
    roots.push(
        std::env::temp_dir()
            .canonicalize()
            .unwrap_or_else(|_| std::env::temp_dir()),
    );

    roots
}

// ───────────────────────── 单元测试（跨平台） ─────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_config::SandboxConfig;

    #[test]
    fn mode_parses_known_values_and_fails_closed() {
        assert_eq!(OsSandboxMode::parse(""), Some(OsSandboxMode::Off));
        assert_eq!(OsSandboxMode::parse("off"), Some(OsSandboxMode::Off));
        assert_eq!(
            OsSandboxMode::parse("read_only"),
            Some(OsSandboxMode::ReadOnly)
        );
        assert_eq!(
            OsSandboxMode::parse("workspace_write"),
            Some(OsSandboxMode::WorkspaceWrite)
        );
        assert_eq!(
            OsSandboxMode::parse("workspace-write"),
            Some(OsSandboxMode::WorkspaceWrite)
        );
        // 非法值 fail-closed
        assert_eq!(OsSandboxMode::parse("yolo-mode"), None);
    }

    #[test]
    fn from_config_defaults_to_off() {
        assert!(OsSandboxPolicy::from_config(&SandboxConfig::default()).is_none());
        let cfg = SandboxConfig {
            os: "nonsense".to_string(),
            ..SandboxConfig::default()
        };
        // 非法值回落 Off → None（调用方记录 warning）
        assert!(OsSandboxPolicy::from_config(&cfg).is_none());
    }

    // 以下两个用例依赖 from_config 产出策略——一期仅 Linux 平台返回 Some。
    #[cfg(target_os = "linux")]
    #[test]
    fn from_config_collects_workspace_and_extra_writable() {
        let cfg = SandboxConfig {
            os: "workspace_write".to_string(),
            workspace_root: "/tmp/ws".to_string(),
            allow_write: vec!["/tmp/extra".to_string()],
            writable_roots: vec![dtcloud_code_config::WritableRootConfig {
                root: "/data/shared".to_string(),
                read_only_subpaths: vec![],
            }],
            ..Default::default()
        };
        let policy = OsSandboxPolicy::from_config(&cfg).expect("policy");
        assert_eq!(policy.mode, OsSandboxMode::WorkspaceWrite);
        assert_eq!(policy.workspace_root, PathBuf::from("/tmp/ws"));
        assert_eq!(policy.extra_writable.len(), 2);
        assert!(policy.extra_writable.contains(&PathBuf::from("/tmp/extra")));
        assert!(policy
            .extra_writable
            .contains(&PathBuf::from("/data/shared")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn from_config_workspace_defaults_to_cwd() {
        let cfg = SandboxConfig {
            os: "read_only".to_string(),
            ..Default::default()
        };
        let policy = OsSandboxPolicy::from_config(&cfg).expect("policy");
        assert_eq!(policy.mode, OsSandboxMode::ReadOnly);
        assert_eq!(
            policy.workspace_root,
            std::env::current_dir().unwrap_or_default()
        );
    }
}

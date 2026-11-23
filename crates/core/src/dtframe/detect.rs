//! dt_frame 工作区与托管参考源码的本地检测。
//!
//! 判定规则拆成只接收 `&str` 的纯函数（[`manifest_indicates_dtframe`] /
//! [`lockfile_indicates_dtframe`] / [`workspace_version`]），不碰盘即可单测；
//! 真正的目录遍历只在 [`detect_workspace`] 里。

use std::path::{Path, PathBuf};

use super::dtframe_base_path;

/// 已识别的 dt_frame 工作区，或依赖 dt_frame 的下游项目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DtFrameWorkspace {
    /// 根目录（含根 `Cargo.toml`）。
    pub root: PathBuf,
    /// 工作区取根 `Cargo.toml` 的 `[workspace.package].version`；
    /// 下游项目取 `Cargo.lock` 里 `dtadmin` 的版本。
    pub version: Option<String>,
    /// dtadmin crate 目录。下游项目的源码在 cargo 的 git 检出里，为 `None`。
    pub dtadmin_dir: Option<PathBuf>,
}

impl DtFrameWorkspace {
    /// 是否为 dt_frame 工作区检出。dtadmin 没有扩展机制，只有检出内才能新增业务模块。
    #[must_use]
    pub fn is_checkout(&self) -> bool {
        self.dtadmin_dir.is_some()
    }
}

/// `Cargo.toml` 的文本是否指向 dt_frame。
///
/// 只认强特征——`dt` 是两位前缀，`dthttp`/`dtdb` 这类名字不足以定性：
/// - 工作区根：`[workspace.dependencies]` 把 `dterror`/`dtlog` 重映射为
///   `package = "dtframe-error"` / `"dtframe-log"`（发布名，crates.io 上唯一）；
/// - 下游项目：依赖来自 dt_frame 仓库（`git = ".../dt_frame.git"`）；
/// - 下游项目：依赖门面 crate `dtframe` 或 `dtadmin`。
pub fn manifest_indicates_dtframe(cargo_toml: &str) -> bool {
    cargo_toml.lines().any(|line| {
        let line = line.trim();
        line.contains("dt_frame.git")
            || ["dtframe-error", "dtframe-log", "dtframe"]
                .iter()
                .any(|name| line.contains(&format!("package = \"{name}\"")))
            || is_dependency_line(line, "dtframe")
            || is_dependency_line(line, "dtadmin")
    })
}

/// `name = ...` / `name.workspace = true` 形式的依赖行（TOML 键为裸标识符）。
fn is_dependency_line(line: &str, name: &str) -> bool {
    match line.strip_prefix(name) {
        Some(rest) => rest.starts_with(" =") || rest.starts_with(".workspace"),
        None => false,
    }
}

/// `Cargo.lock` 的文本里是否有 dt_frame 的 crate。
///
/// 只认发布名唯一的四个；`dterror`/`dtlog`/`dt` 在 crates.io 上是别人的同名包。
pub fn lockfile_indicates_dtframe(cargo_lock: &str) -> bool {
    cargo_lock.lines().any(|line| {
        matches!(
            line.trim(),
            "name = \"dtframe\""
                | "name = \"dtframe-error\""
                | "name = \"dtframe-log\""
                | "name = \"dtadmin\""
        )
    })
}

/// 取根 `Cargo.toml` 里 `[workspace.package]` 的 `version`。
pub fn workspace_version(cargo_toml: &str) -> Option<String> {
    let mut in_section = false;
    for line in cargo_toml.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_section = line == "[workspace.package]";
        } else if in_section {
            if let Some(v) = assigned_value(line, "version") {
                return Some(v);
            }
        }
    }
    None
}

/// 取 `Cargo.lock` 里某个 package 的 `version`（紧随其 `name = "..."` 之后）。
pub fn lockfile_version(cargo_lock: &str, package: &str) -> Option<String> {
    let want = format!("name = \"{package}\"");
    let mut found = false;
    for line in cargo_lock.lines() {
        let line = line.trim();
        if line == want {
            found = true;
        } else if found {
            // 同一个 [[package]] 块内 version 紧跟 name；遇到别的键说明块已结束。
            return assigned_value(line, "version");
        }
    }
    None
}

/// `key = "value"` 行去掉键与引号后的值。
fn assigned_value(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?.trim_start();
    let rest = rest.strip_prefix('=')?.trim();
    Some(rest.trim_matches('"').to_string())
}

/// 从 `start` 逐级向上找 dt_frame 工作区根。
///
/// 命中条件（任一）：根 `Cargo.toml` 指向 dt_frame；`Cargo.lock` 含 dt_frame 的 crate；
/// 或存在 `crates/dtadmin/src/app.rs`（fork 改过依赖声明时仍能认出）。
pub fn detect_workspace(start: &Path) -> Option<DtFrameWorkspace> {
    for dir in start.ancestors() {
        if !dir.is_dir() {
            continue;
        }
        let dtadmin_dir = dir.join("crates").join("dtadmin");
        let has_dtadmin_crate = dtadmin_dir.join("Cargo.toml").is_file()
            && dtadmin_dir.join("src").join("app.rs").is_file();

        let manifest = read_text(&dir.join("Cargo.toml"));
        let by_manifest = manifest.as_deref().is_some_and(manifest_indicates_dtframe);
        // Cargo.lock 可能有上 MB：只有这一层确实是项目根时才读一次。
        let lock = if has_dtadmin_crate || manifest.is_none() {
            None
        } else {
            read_text(&dir.join("Cargo.lock"))
        };
        let by_lock = lock.as_deref().is_some_and(lockfile_indicates_dtframe);
        if !(has_dtadmin_crate || by_manifest || by_lock) {
            continue;
        }

        let version = manifest
            .as_deref()
            .and_then(workspace_version)
            .or_else(|| lock.as_deref().and_then(|l| lockfile_version(l, "dtadmin")));
        return Some(DtFrameWorkspace {
            root: dir.to_path_buf(),
            version,
            dtadmin_dir: has_dtadmin_crate.then_some(dtadmin_dir),
        });
    }
    None
}

fn read_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().filter(|s| !s.is_empty())
}

/// 当前会话所在的 dt_frame 工作区。
///
/// 依次尝试 agent 工厂记下的项目根（`DTCLOUD_CODE_PROJECT_ROOT`，agent 切换目录后仍指向
/// 用户打开的目录）与进程 cwd；都不在 dt_frame 工作区内时返回 `None`。
pub fn current_workspace() -> Option<DtFrameWorkspace> {
    let from_project_root = std::env::var_os("DTCLOUD_CODE_PROJECT_ROOT")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .and_then(|p| detect_workspace(&p));
    from_project_root.or_else(|| {
        std::env::current_dir()
            .ok()
            .and_then(|cwd| detect_workspace(&cwd))
    })
}

/// 本机是否克隆了 dt_frame 参考源码（`~/.dtcloud-code/dtframe/`）。
///
/// 参考源码只服务 `dtcode init/new/update dtframe`，不参与工作区判定。
pub fn detect_dtframe() -> bool {
    dtframe_base_path().join(".git").exists()
}

/// 用户输入是否提到 dt_frame（用于不在工作区时的提示）。轻量关键词，不阻塞聊天。
pub fn is_dtframe_intent(text: &str) -> bool {
    let lower = text.to_lowercase();
    const KEYWORDS: &[&str] = &["dt_frame", "dtframe", "dtadmin", "goframe", "gf-rust"];
    KEYWORDS.iter().any(|kw| lower.contains(kw))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// dt_frame 根 Cargo.toml 的关键行（节选）。
    const ROOT_MANIFEST: &str = r#"
[workspace]
resolver = "2"
members = ["crates/*"]

[workspace.package]
version = "0.2.1"
edition = "2021"

[workspace.dependencies]
dterror = { path = "crates/dterror", package = "dtframe-error", version = "0.2.1" }
dtlog = { path = "crates/dtlog", package = "dtframe-log", version = "0.2.1" }
dtadmin = { path = "crates/dtadmin", version = "0.2.1" }
tokio = { version = "1", features = ["full"] }
"#;

    /// 与 dt_frame 无关的 Rust workspace（形似本仓库）。
    const PLAIN_MANIFEST: &str = r#"
[workspace]
resolver = "2"
members = ["crates/*"]

[workspace.package]
version = "0.10.0"

[workspace.dependencies]
serde = { version = "1", features = ["derive"] }
dthttp = "1"
dtadmin_tools = "0.1"
"#;

    const DTFRAME_LOCK_EXCERPT: &str = r#"
[[package]]
name = "dtadmin"
version = "0.2.1"

[[package]]
name = "dterror"
version = "0.2.1"
"#;

    #[test]
    fn manifest_detects_workspace_root() {
        assert!(manifest_indicates_dtframe(ROOT_MANIFEST));
    }

    #[test]
    fn manifest_detects_downstream_project() {
        assert!(manifest_indicates_dtframe(
            "dtadmin = { git = \"https://gitee.com/xingyun666666/dt_frame.git\" }\n"
        ));
        assert!(manifest_indicates_dtframe("dtframe = \"0.2\"\n"));
    }

    #[test]
    fn manifest_ignores_plain_rust_and_look_alike_names() {
        // 两位前缀 dt + 近似名都不算：只有 dthttp / dtadmin_tools 不指向 dt_frame。
        assert!(!manifest_indicates_dtframe(PLAIN_MANIFEST));
        assert!(!manifest_indicates_dtframe(""));
    }

    #[test]
    fn lockfile_detects_only_unique_publish_names() {
        assert!(lockfile_indicates_dtframe(DTFRAME_LOCK_EXCERPT));
        assert!(lockfile_indicates_dtframe("name = \"dtframe-error\"\n"));
        // crates.io 上的同名包 dterror / dtlog / dt 不算。
        assert!(!lockfile_indicates_dtframe(
            "name = \"dterror\"\nname = \"dtlog\"\nname = \"dt\"\n"
        ));
    }

    #[test]
    fn workspace_version_reads_workspace_package_section_only() {
        assert_eq!(workspace_version(ROOT_MANIFEST).as_deref(), Some("0.2.1"));
        // 依赖行里的 version 不属于 [workspace.package]。
        assert_eq!(workspace_version("[package]\nversion = \"9.9.9\"\n"), None);
    }

    #[test]
    fn lockfile_version_follows_the_named_package() {
        assert_eq!(
            lockfile_version(DTFRAME_LOCK_EXCERPT, "dtadmin").as_deref(),
            Some("0.2.1")
        );
        assert_eq!(lockfile_version(DTFRAME_LOCK_EXCERPT, "dtframe"), None);
    }

    fn write(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn detect_workspace_resolves_checkout_root_from_nested_dir() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write(&root.join("Cargo.toml"), ROOT_MANIFEST);
        write(&root.join("Cargo.lock"), DTFRAME_LOCK_EXCERPT);
        write(
            &root.join("crates/dtadmin/Cargo.toml"),
            "[package]\nname = \"dtadmin\"\n",
        );
        write(
            &root.join("crates/dtadmin/src/app.rs"),
            "pub struct AdminApp;\n",
        );
        let nested = root.join("crates/dtdb/src");
        std::fs::create_dir_all(&nested).unwrap();

        let ws = detect_workspace(&nested).unwrap();
        assert_eq!(ws.root, root);
        assert_eq!(ws.version.as_deref(), Some("0.2.1"));
        assert!(ws.is_checkout());
        assert_eq!(ws.dtadmin_dir, Some(root.join("crates/dtadmin")));
    }

    #[test]
    fn detect_workspace_recognises_checkout_without_remap_line() {
        // fork 改了根 Cargo.toml 的依赖写法：靠 crates/dtadmin/src/app.rs 认出。
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write(&root.join("Cargo.toml"), PLAIN_MANIFEST);
        write(&root.join("crates/dtadmin/Cargo.toml"), "[package]\n");
        write(&root.join("crates/dtadmin/src/app.rs"), "");

        let ws = detect_workspace(root).unwrap();
        assert!(ws.is_checkout());
        assert_eq!(ws.version.as_deref(), Some("0.10.0"));
    }

    #[test]
    fn detect_workspace_recognises_downstream_without_checkout() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write(
            &root.join("Cargo.toml"),
            "[package]\nname = \"my-app\"\ndtadmin = { git = \"https://gitee.com/xingyun666666/dt_frame.git\" }\n",
        );
        write(&root.join("Cargo.lock"), DTFRAME_LOCK_EXCERPT);

        let ws = detect_workspace(root).unwrap();
        assert!(!ws.is_checkout(), "downstream has no crates/dtadmin");
        assert_eq!(ws.dtadmin_dir, None);
        assert_eq!(ws.version.as_deref(), Some("0.2.1"));
    }

    #[test]
    fn detect_workspace_falls_back_to_lockfile_when_manifest_is_not_specific() {
        // 依赖只写了 crate 名、lock 里才看得出发布名：版本取不到 dtadmin 就留空。
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write(
            &root.join("Cargo.toml"),
            "[package]\nname = \"my-app\"\ndthttp = \"0.2\"\n",
        );
        write(
            &root.join("Cargo.lock"),
            "name = \"dtframe-error\"\nversion = \"0.2.1\"\n",
        );

        let ws = detect_workspace(root).unwrap();
        assert!(!ws.is_checkout());
        assert_eq!(ws.version, None);
    }

    #[test]
    fn detect_workspace_ignores_plain_rust_project() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write(&root.join("Cargo.toml"), PLAIN_MANIFEST);
        write(
            &root.join("Cargo.lock"),
            "[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\n",
        );

        assert_eq!(detect_workspace(&root.join("src")), None);
    }

    #[test]
    fn intent_keywords_match_dt_frame_mentions() {
        assert!(is_dtframe_intent("帮我在 dt_frame 里加一个订单模块"));
        assert!(is_dtframe_intent("DTAdmin 的路由怎么注册"));
        assert!(!is_dtframe_intent("给 DTCloud 加一个 sale 模块"));
    }
}

//! Rules 规则文件管理：侧栏 rules 面板的服务端逻辑（desktop Tauri 命令与
//! serve HTTP 端点共用薄壳之下）。
//!
//! 白名单只允许运行时会真实加载的规则文件，IPC/HTTP 不能写任意路径：
//! - 全局：`~/.dtcloud-code/AGENTS.md` / `~/.dtcloud-code/CLAUDE.md`
//! - 项目根：`AGENTS.md` / `CLAUDE.md` / `.cursorrules` / `.dtcloud-code.md`
//!
//! 项目规则对客户端暴露为裸文件名（如 `AGENTS.md`），相对 `project_root`
//! 解析；全局规则暴露为绝对路径字符串（与 desktop 面板既有契约一致）。
//!
//! 读用 `tokio::fs`，写走 `spawn_blocking` + [`crate::util::atomic_write`]
//! （临时文件 + rename，崩溃不留半写文件），异步路径不做阻塞 IO。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 允许操作的项目根规则文件名（精确匹配，不接受子目录/`./` 前缀变体）。
pub const PROJECT_RULE_FILES: [&str; 4] =
    ["AGENTS.md", "CLAUDE.md", ".cursorrules", ".dtcloud-code.md"];

/// 全局规则文件名（位于 `<home>/.dtcloud-code/` 下）。
const GLOBAL_RULE_FILES: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];

/// 一个规则文件的列表项。`path` 即客户端回传给 save/delete 的标识：
/// 项目规则为裸文件名，全局规则为绝对路径字符串。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuleFile {
    pub name: String,
    pub path: String,
    /// `global`（home 下）或 `project`（项目根）。
    pub source: String,
    pub content: String,
}

#[derive(thiserror::Error, Debug)]
pub enum RulesError {
    /// 路径不在全局/项目白名单内（HTTP 403）。
    #[error("只能操作受支持的全局或项目规则文件")]
    PathNotAllowed,
    /// 创建目标是白名单外的文件名（HTTP 403）。
    #[error("只能创建受支持的项目规则文件")]
    CreateNotAllowed,
    /// 删除目标是全局规则或白名单外路径（HTTP 403）。
    #[error("只能删除项目规则文件")]
    DeleteNotAllowed,
    /// create 语义要求目标不存在（HTTP 409）。
    #[error("规则文件已存在: {0}")]
    AlreadyExists(String),
    /// 底层 IO 失败，context 为操作名（"保存失败"/"创建失败"/"删除失败"）。
    #[error("{context}: {source}")]
    Io {
        context: &'static str,
        source: std::io::Error,
    },
}

/// 是否是允许操作的项目规则文件名（精确匹配白名单）。
#[must_use]
pub fn is_project_rule(path: &str) -> bool {
    PROJECT_RULE_FILES.contains(&path)
}

fn global_rule_path(home: &Path, name: &str) -> PathBuf {
    home.join(".dtcloud-code").join(name)
}

/// 校验 save 路径：项目规则裸文件名，或与注入 home 拼接出的全局规则
/// 绝对路径字符串精确相等。纯函数，供 Tauri/serve 薄壳同步校验。
pub fn validate_rule_path(path: &str, home: Option<&Path>) -> Result<(), RulesError> {
    if is_project_rule(path) {
        return Ok(());
    }
    if let Some(home) = home {
        for name in GLOBAL_RULE_FILES {
            if global_rule_path(home, name).to_string_lossy() == path {
                return Ok(());
            }
        }
    }
    Err(RulesError::PathNotAllowed)
}

/// 把客户端提交的 path 解析为实际文件系统路径（已先过白名单）。
fn resolve_rule_path(
    path: &str,
    home: Option<&Path>,
    project_root: &Path,
) -> Result<PathBuf, RulesError> {
    validate_rule_path(path, home)?;
    if is_project_rule(path) {
        Ok(project_root.join(path))
    } else {
        // 全局规则：path 已是绝对路径字符串。
        Ok(PathBuf::from(path))
    }
}

/// 列出全局 + 项目规则（仅已存在的文件）。全局在前，项目在后。
///
/// `home` 为 `None`（$HOME 无法解析）时跳过全局规则，与 desktop 原行为
/// 一致（空 home 拼出的路径不存在，同样被跳过）。
pub async fn list_rules(home: Option<&Path>, project_root: &Path) -> Vec<RuleFile> {
    let mut rules = Vec::new();
    if let Some(home) = home {
        for name in GLOBAL_RULE_FILES {
            let fs_path = global_rule_path(home, name);
            push_if_exists(
                &mut rules,
                &fs_path,
                fs_path.to_string_lossy().into_owned(),
                "global",
            )
            .await;
        }
    }
    for name in PROJECT_RULE_FILES {
        let fs_path = project_root.join(name);
        push_if_exists(&mut rules, &fs_path, name.to_string(), "project").await;
    }
    rules
}

async fn push_if_exists(
    rules: &mut Vec<RuleFile>,
    fs_path: &Path,
    display_path: String,
    source: &str,
) {
    if tokio::fs::try_exists(fs_path).await.unwrap_or(false) {
        let content = tokio::fs::read_to_string(fs_path).await.unwrap_or_default();
        rules.push(RuleFile {
            name: fs_path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
            path: display_path,
            source: source.to_string(),
            content,
        });
    }
}

async fn atomic_write_async(
    fs_path: PathBuf,
    content: String,
    context: &'static str,
) -> Result<(), RulesError> {
    tokio::task::spawn_blocking(move || crate::util::atomic_write(&fs_path, content.as_bytes()))
        .await
        .map_err(|e| RulesError::Io {
            context,
            source: std::io::Error::other(e),
        })?
        .map_err(|source| RulesError::Io { context, source })
}

/// 保存规则文件（全局或项目白名单路径，覆盖写）。
pub async fn save_rule(
    home: Option<&Path>,
    project_root: &Path,
    path: &str,
    content: &str,
) -> Result<(), RulesError> {
    let fs_path = resolve_rule_path(path, home, project_root)?;
    atomic_write_async(fs_path, content.to_string(), "保存失败").await
}

/// 创建新项目规则文件（仅项目白名单；已存在则报错，不覆盖）。
pub async fn create_rule(project_root: &Path, name: &str, content: &str) -> Result<(), RulesError> {
    if !is_project_rule(name) {
        return Err(RulesError::CreateNotAllowed);
    }
    let fs_path = project_root.join(name);
    if tokio::fs::try_exists(&fs_path).await.unwrap_or(false) {
        return Err(RulesError::AlreadyExists(name.to_string()));
    }
    atomic_write_async(fs_path, content.to_string(), "创建失败").await
}

/// 删除项目规则文件（仅项目级可删；不存在视为成功，幂等）。
pub async fn delete_rule(project_root: &Path, path: &str) -> Result<(), RulesError> {
    if !is_project_rule(path) {
        return Err(RulesError::DeleteNotAllowed);
    }
    let fs_path = project_root.join(path);
    if tokio::fs::try_exists(&fs_path).await.unwrap_or(false) {
        tokio::fs::remove_file(&fs_path)
            .await
            .map_err(|source| RulesError::Io {
                context: "删除失败",
                source,
            })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn write(path: &Path, body: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, body).unwrap();
    }

    // 全部用注入的 TempDir home/project_root，绝不触碰真实 $HOME 或进程 cwd。

    #[test]
    fn whitelist_accepts_only_recognized_names() {
        assert!(is_project_rule("AGENTS.md"));
        assert!(is_project_rule(".cursorrules"));
        assert!(!is_project_rule("custom.md"));
        // 白名单是精确匹配：路径变体一律拒绝。
        assert!(!is_project_rule("./AGENTS.md"));
        assert!(!is_project_rule("sub/AGENTS.md"));
        assert!(!is_project_rule("../outside.md"));
    }

    #[test]
    fn validate_accepts_global_paths_from_injected_home() {
        let home = TempDir::new().unwrap();
        let global = global_rule_path(home.path(), "AGENTS.md")
            .to_string_lossy()
            .into_owned();
        assert!(validate_rule_path(&global, Some(home.path())).is_ok());
        // 别的 home 拼出的全局路径不应通过。
        let other = TempDir::new().unwrap();
        assert!(validate_rule_path(&global, Some(other.path())).is_err());
        // 无 home 时全局路径一律拒绝。
        assert!(validate_rule_path(&global, None).is_err());
        assert_eq!(
            validate_rule_path("../outside.md", Some(home.path())).unwrap_err(),
            RulesError::PathNotAllowed
        );
    }

    impl PartialEq for RulesError {
        fn eq(&self, other: &Self) -> bool {
            self.to_string() == other.to_string()
        }
    }

    #[tokio::test]
    async fn list_rules_global_first_then_project() {
        let home = TempDir::new().unwrap();
        let project = TempDir::new().unwrap();
        write(&global_rule_path(home.path(), "AGENTS.md"), "global rules");
        write(&project.path().join("AGENTS.md"), "project rules");
        write(&project.path().join(".cursorrules"), "cursor");

        let rules = list_rules(Some(home.path()), project.path()).await;
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0].source, "global");
        assert_eq!(rules[0].content, "global rules");
        assert_eq!(rules[1].source, "project");
        assert_eq!(rules[1].path, "AGENTS.md");
        assert_eq!(rules[1].name, "AGENTS.md");
        assert_eq!(rules[2].path, ".cursorrules");
    }

    #[tokio::test]
    async fn list_rules_skips_globals_when_home_missing() {
        let project = TempDir::new().unwrap();
        write(&project.path().join("CLAUDE.md"), "p");
        let rules = list_rules(None, project.path()).await;
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].source, "project");
    }

    #[tokio::test]
    async fn save_roundtrips_project_and_global() {
        let home = TempDir::new().unwrap();
        let project = TempDir::new().unwrap();
        write(&project.path().join("AGENTS.md"), "old");

        save_rule(Some(home.path()), project.path(), "AGENTS.md", "new body")
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(project.path().join("AGENTS.md")).unwrap(),
            "new body"
        );

        // 全局路径写（目录不存在时 atomic_write 会创建父目录）。
        let global = global_rule_path(home.path(), "CLAUDE.md")
            .to_string_lossy()
            .into_owned();
        save_rule(Some(home.path()), project.path(), &global, "g")
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(global_rule_path(home.path(), "CLAUDE.md")).unwrap(),
            "g"
        );

        // 白名单外路径拒绝。
        let err = save_rule(Some(home.path()), project.path(), "/tmp/evil.md", "x")
            .await
            .unwrap_err();
        assert_eq!(err, RulesError::PathNotAllowed);
    }

    #[tokio::test]
    async fn create_refuses_existing_and_non_whitelisted() {
        let project = TempDir::new().unwrap();
        create_rule(project.path(), "AGENTS.md", "body")
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(project.path().join("AGENTS.md")).unwrap(),
            "body"
        );

        let err = create_rule(project.path(), "AGENTS.md", "overwrite")
            .await
            .unwrap_err();
        assert_eq!(err, RulesError::AlreadyExists("AGENTS.md".to_string()));
        // 内容未被覆盖。
        assert_eq!(
            std::fs::read_to_string(project.path().join("AGENTS.md")).unwrap(),
            "body"
        );

        let err = create_rule(project.path(), "custom.md", "x")
            .await
            .unwrap_err();
        assert_eq!(err, RulesError::CreateNotAllowed);
    }

    #[tokio::test]
    async fn delete_project_only_and_idempotent() {
        let home = TempDir::new().unwrap();
        let project = TempDir::new().unwrap();
        write(&project.path().join("CLAUDE.md"), "p");

        // 全局规则不可删。
        let global = global_rule_path(home.path(), "AGENTS.md")
            .to_string_lossy()
            .into_owned();
        let err = delete_rule(project.path(), &global).await.unwrap_err();
        assert_eq!(err, RulesError::DeleteNotAllowed);

        delete_rule(project.path(), "CLAUDE.md").await.unwrap();
        assert!(!project.path().join("CLAUDE.md").exists());
        // 删除不存在的项目规则是幂等成功。
        delete_rule(project.path(), "CLAUDE.md").await.unwrap();
    }
}

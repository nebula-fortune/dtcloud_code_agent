//! 声明式自定义代理（`.dtcloud-code/agents/*.md`，桌面端既有约定的 core 提升）。
//!
//! 文件格式与桌面 `commands/agents.rs` 同口径：可选 `---` frontmatter
//! （`description:` / `model:` / `tools:` CSV / `provider:` 仅解析告警），
//! body 即 system prompt；文件名（去 `.md`）= 代理名。发现顺序与 skills 一致：
//! 全局 `~/.dtcloud-code/agents/` → 项目 `<cwd>/.dtcloud-code/agents/`
//! （同名项目层覆盖全局层）。
//!
//! 安全底线：项目层声明是**不可信仓库内容可触达的 system prompt 注入面**，
//! 与项目 hooks.json 同一信任模型——工作区不受信时排除项目层并一次性提示
//! （`hook.rs::load_executor_gated` 范式，fail-closed）。

use std::path::{Path, PathBuf};

/// 内置 subagent 角色名（与 `agent/subagent.rs::subagent_role_prompt` 的 match
/// 臂及 tool-builtin schema 保持同步）。声明文件不得占用这些名字。
pub(crate) const BUILTIN_ROLES: [&str; 6] = [
    "general",
    "explore",
    "scout",
    "reviewer",
    "tester",
    "architect",
];

/// 内置角色的 (name, 描述) 对（serve `/api/agents` 等展示面用）。
pub fn builtin_roles() -> &'static [(&'static str, &'static str)] {
    &[
        ("general", "general-purpose sub-agent"),
        ("explore", "codebase survey (read-only)"),
        ("scout", "quick pattern/config scan"),
        ("reviewer", "code review by severity"),
        ("tester", "test authoring for untested paths"),
        ("architect", "architecture review"),
    ]
}

/// 一个声明式自定义代理。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentDeclaration {
    pub name: String,
    pub description: String,
    /// 子代理 model_override（应属于当前 provider 的模型清单）。
    pub model: Option<String>,
    /// 子代理工具子集（canonical family 名，CSV 解析）；None = 不限制。
    pub tools: Option<Vec<String>>,
    pub system_prompt: String,
    pub source: AgentSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentSource {
    Global,
    Project,
}

impl AgentSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
        }
    }
}

/// 按当前工作区加载全部声明（生产入口：cwd + 用户级受信路径快照）。
/// 每次 spawn 现读（use_skill 重载先例），无缓存一致性负担。
pub fn load_all() -> Vec<AgentDeclaration> {
    let global_dir = crate::util::dtcloud_data_dir().map(|dir| dir.join("agents"));
    match std::env::current_dir() {
        Ok(cwd) => {
            let entries = dtcloud_code_config::trust::trusted_paths();
            let fingerprints = dtcloud_code_config::trust::trusted_fingerprints();
            load_all_gated_with(global_dir.as_deref(), Some(&cwd), &entries, &fingerprints).0
        }
        Err(_) => load_all_gated_with(global_dir.as_deref(), None, &[], &Default::default()).0,
    }
}

/// 信任门控后的发现内核（[`load_all`] 的可测版本，注入 global_dir/workspace/
/// 受信路径快照，避免耦合进程 HOME / cwd）。返回 (声明列表, 项目层是否被拦)。
fn load_all_gated_with(
    global_dir: Option<&Path>,
    workspace: Option<&Path>,
    trusted_entries: &[String],
    fingerprints: &std::collections::BTreeMap<String, String>,
) -> (Vec<AgentDeclaration>, bool) {
    let mut declarations: Vec<AgentDeclaration> = Vec::new();
    let load_dir = |dir: &Path, source: AgentSource, out: &mut Vec<AgentDeclaration>| {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return; // 目录不存在 = 无声明，正常路径
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "md"))
            .collect();
        files.sort();
        for path in files {
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if let Err(reason) = validate_agent_name(stem) {
                tracing::warn!(path = %path.display(), reason, "invalid agent declaration name skipped");
                continue;
            }
            if BUILTIN_ROLES.contains(&stem) {
                tracing::warn!(
                    path = %path.display(),
                    "agent declaration shadows a builtin role; skipped (builtin wins)"
                );
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&path) else {
                tracing::warn!(path = %path.display(), "agent declaration unreadable, skipped");
                continue;
            };
            match parse_declaration(stem, &content) {
                Ok(mut decl) => {
                    decl.source = source;
                    // 项目层覆盖全局层（更具体者优先）；同层重名先到先得。
                    if let Some(existing) = out
                        .iter_mut()
                        .find(|d| d.name == decl.name && d.source != source)
                    {
                        *existing = decl;
                    } else if out.iter().any(|d| d.name == decl.name) {
                        tracing::warn!(name = %stem, "duplicate agent declaration in the same layer, first wins");
                    } else {
                        out.push(decl);
                    }
                }
                Err(reason) => {
                    tracing::warn!(path = %path.display(), reason, "invalid agent declaration skipped");
                }
            }
        }
    };

    if let Some(dir) = global_dir {
        load_dir(dir, AgentSource::Global, &mut declarations);
    }
    // 项目层是「不可信仓库内容可触达的 system prompt 注入面」，与 hooks 同一
    // 信任模型：路径 + 内容指纹双判（15.0a——此前只判路径，授权过的仓库一次
    // pull 换掉 agent 声明也不会被发现）。指纹面包含 agents 目录本身
    // （`trust::project_surface_fingerprint` v2）。
    let mut project_gate: Option<dtcloud_code_config::trust::TrustStatus> = None;
    if let Some(ws) = workspace {
        let project_dir = ws.join(".dtcloud-code").join("agents");
        let status = dtcloud_code_config::trust::trust_status_with_fingerprints(
            ws,
            trusted_entries,
            fingerprints,
        );
        if project_dir.exists() && status != dtcloud_code_config::trust::TrustStatus::Trusted {
            project_gate = Some(status);
        } else {
            load_dir(&project_dir, AgentSource::Project, &mut declarations);
        }
    }
    match project_gate {
        Some(dtcloud_code_config::trust::TrustStatus::ContentChanged) => {
            dtcloud_code_config::trust::note_content_changed_once();
        }
        Some(_) => {
            dtcloud_code_config::trust::note_untrusted_once();
        }
        None => {}
    }
    (declarations, project_gate.is_some())
}

/// 代理名校验：与桌面 `commands/agents.rs::validate_agent_name` 同规则——
/// 字母/数字/下划线/连字符/点，禁止路径分隔与 `..`（一层目录内）。
pub(crate) fn validate_agent_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.contains(['/', '\\'])
        || name.contains("..")
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err("Agent 名称只能包含字母、数字、下划线、连字符和点".to_string());
    }
    Ok(())
}

/// 解析一个 `.md` 声明文件（frontmatter 可选；body = system prompt）。
fn parse_declaration(name: &str, content: &str) -> Result<AgentDeclaration, String> {
    let mut description = String::new();
    let mut model: Option<String> = None;
    let mut tools: Option<Vec<String>> = None;
    let mut provider: Option<String> = None;
    let body;

    if content.starts_with("---") {
        let parts: Vec<&str> = content.splitn(3, "---").collect();
        if parts.len() < 3 {
            return Err("frontmatter not closed (expected --- ... ---)".to_string());
        }
        for line in parts[1].lines() {
            let line = line.trim();
            if let Some(v) = line.strip_prefix("description:") {
                description = v.trim().trim_matches('"').to_string();
            } else if let Some(v) = line.strip_prefix("model:") {
                let v = v.trim().trim_matches('"').to_string();
                if !v.is_empty() {
                    model = Some(v);
                }
            } else if let Some(v) = line.strip_prefix("tools:") {
                let list: Vec<String> = v
                    .split(',')
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
                    .collect();
                if !list.is_empty() {
                    tools = Some(list);
                }
            } else if let Some(v) = line.strip_prefix("provider:") {
                provider = Some(v.trim().trim_matches('"').to_string());
            }
        }
        body = parts[2].trim().to_string();
    } else {
        // 无 frontmatter：全文即 prompt，首行作描述（桌面 parse_agent_md 同款）。
        body = content.trim().to_string();
        description = content.lines().next().unwrap_or("").trim().to_string();
    }

    if body.is_empty() {
        return Err("system prompt body is empty".to_string());
    }
    if provider.is_some() {
        // 桌面字段口径兼容：core 的 inline 子代理硬继承父 provider Arc，
        // provider 切换需重建 provider（REMAINING_TECH_DEBT §13 留账）。
        tracing::warn!(
            agent = %name,
            "agent declaration has 'provider' set; core inline sub-agents inherit the parent provider and ignore this field"
        );
    }

    Ok(AgentDeclaration {
        name: name.to_string(),
        description,
        model,
        tools,
        system_prompt: body,
        source: AgentSource::Global,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// 在给定的 agents 目录直写一个声明文件（路径由测试精确控制，
    /// 不做 .dtcloud-code 嵌套假设）。
    fn write_md(agents_dir: &Path, name: &str, content: &str) -> PathBuf {
        fs::create_dir_all(agents_dir).expect("create agents dir");
        let path = agents_dir.join(format!("{name}.md"));
        fs::write(&path, content).expect("write declaration");
        path
    }

    /// 项目层 agents 目录（`<ws>/.dtcloud-code/agents`）。
    fn project_agents_dir(ws: &Path) -> PathBuf {
        ws.join(".dtcloud-code").join("agents")
    }

    #[test]
    fn parses_frontmatter_fields_and_body() {
        let decl = parse_declaration(
            "api-reviewer",
            "---\ndescription: Reviews API modules\nmodel: glm-4.7\ntools: read_file, grep ,  \nprovider: zhipu\n---\nYou are an API reviewer.\nBe strict.",
        )
        .expect("parses");
        assert_eq!(decl.name, "api-reviewer");
        assert_eq!(decl.description, "Reviews API modules");
        assert_eq!(decl.model.as_deref(), Some("glm-4.7"));
        assert_eq!(
            decl.tools.as_deref(),
            Some(&["read_file".to_string(), "grep".to_string()][..])
        );
        assert_eq!(decl.system_prompt, "You are an API reviewer.\nBe strict.");
    }

    #[test]
    fn parses_no_frontmatter_body_and_first_line_description() {
        let decl =
            parse_declaration("plain", "First line description\nBody prompt.").expect("parses");
        assert_eq!(decl.description, "First line description");
        assert_eq!(decl.system_prompt, "First line description\nBody prompt.");
        assert!(decl.model.is_none() && decl.tools.is_none());
    }

    #[test]
    fn rejects_empty_body_and_unclosed_frontmatter() {
        assert!(parse_declaration("a", "---\ndescription: x\n---\n\n").is_err());
        assert!(parse_declaration("a", "---\ndescription: x\nno close").is_err());
    }

    #[test]
    fn name_validation_mirrors_desktop_rules() {
        assert!(validate_agent_name("api-reviewer_1.v2").is_ok());
        assert!(validate_agent_name("").is_err());
        assert!(validate_agent_name("../evil").is_err());
        assert!(validate_agent_name("a/b").is_err());
        assert!(validate_agent_name("a\\b").is_err());
        assert!(validate_agent_name("has space").is_err());
    }

    #[test]
    fn builtin_role_names_are_rejected_at_discovery() {
        let agents_dir = tempfile::TempDir::new().expect("temp dir");
        write_md(agents_dir.path(), "reviewer", "shadow attempt");
        let (declarations, _gated) =
            load_all_gated_with(Some(agents_dir.path()), None, &[], &Default::default());
        assert!(
            declarations.iter().all(|d| d.name != "reviewer"),
            "builtin shadowing must be skipped: {declarations:?}"
        );
    }

    #[test]
    fn untrusted_project_layer_is_excluded() {
        let ws = tempfile::TempDir::new().expect("temp workspace");
        write_md(
            &project_agents_dir(ws.path()),
            "project-agent",
            "Project prompt.",
        );
        let global_agents = tempfile::TempDir::new().expect("temp global");
        write_md(global_agents.path(), "global-agent", "Global prompt.");

        // cwd 不受信（trusted_entries 为空）→ 项目层排除 + 拦截标记。
        let (declarations, gated) = load_all_gated_with(
            Some(global_agents.path()),
            Some(ws.path()),
            &[],
            &Default::default(),
        );
        assert!(gated, "project layer must be flagged as gated");
        assert!(declarations.iter().all(|d| d.name != "project-agent"));
        assert!(declarations.iter().any(|d| d.name == "global-agent"));

        // cwd 受信且内容与授权一致（指纹库含 v2 指纹）→ 项目层生效。
        let entries = vec![format!("{}/**", ws.path().to_string_lossy())];
        let key = dtcloud_code_config::trust::fingerprint_store_key(ws.path());
        let mut fingerprints = std::collections::BTreeMap::new();
        fingerprints.insert(
            key,
            dtcloud_code_config::trust::project_surface_fingerprint(ws.path()),
        );
        let (declarations, gated) = load_all_gated_with(
            Some(global_agents.path()),
            Some(ws.path()),
            &entries,
            &fingerprints,
        );
        assert!(!gated);
        assert!(declarations.iter().any(|d| d.name == "project-agent"));

        // 路径受信但内容与授权时不同（指纹对不上，比如授权后改了 agent 声明）
        // → 同样拦截。这是 15.0a 补上的洞：此前只判路径。
        let mut stale = std::collections::BTreeMap::new();
        stale.insert(
            dtcloud_code_config::trust::fingerprint_store_key(ws.path()),
            "stale-fingerprint".to_string(),
        );
        let (declarations, gated) = load_all_gated_with(
            Some(global_agents.path()),
            Some(ws.path()),
            &entries,
            &stale,
        );
        assert!(gated, "content change after authorization must gate");
        assert!(declarations.iter().all(|d| d.name != "project-agent"));
    }

    #[test]
    fn project_layer_overrides_global_same_name() {
        let global_agents = tempfile::TempDir::new().expect("temp global");
        let ws = tempfile::TempDir::new().expect("temp workspace");
        write_md(global_agents.path(), "dual", "Global prompt.");
        write_md(&project_agents_dir(ws.path()), "dual", "Project prompt.");

        let entries = vec![format!("{}/**", ws.path().to_string_lossy())];
        let mut fingerprints = std::collections::BTreeMap::new();
        fingerprints.insert(
            dtcloud_code_config::trust::fingerprint_store_key(ws.path()),
            dtcloud_code_config::trust::project_surface_fingerprint(ws.path()),
        );
        let (declarations, _) = load_all_gated_with(
            Some(global_agents.path()),
            Some(ws.path()),
            &entries,
            &fingerprints,
        );
        let dual = declarations
            .iter()
            .find(|d| d.name == "dual")
            .expect("dual exists");
        assert_eq!(dual.system_prompt, "Project prompt.");
        assert_eq!(dual.source, AgentSource::Project);
    }
}

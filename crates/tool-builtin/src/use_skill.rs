//! `use_skill` tool: invoke a named skill with arguments.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct UseSkill;

#[derive(Deserialize)]
struct Args {
    name: String,
    #[serde(default)]
    arguments: String,
}

#[async_trait]
impl Tool for UseSkill {
    fn name(&self) -> &'static str {
        "use_skill"
    }
    fn description(&self) -> &'static str {
        "Invoke a named skill (reusable prompt template) with arguments. Skills are loaded from ~/.dtcloud-code/skills/ and .dtcloud-code/skills/."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "Skill name" },
                "arguments": { "type": "string", "description": "Arguments to pass to the skill template" }
            },
            "required": ["name"]
        })
    }
    fn read_only(&self) -> bool {
        true
    }

    // Batch 7.4 并行 opt-in：execute 纯读（SkillRegistry 扫描 skills 目录 +
    // 模板渲染），不写文件、不动会话；skill-acl 尾注由 dispatch finalize 侧
    // 按调用原序提取并写 active_skill_acl，写点串行，同批多个 use_skill
    // 不会交错覆盖。若 skill 执行未来引入 hooks/脚本等副作用，必须撤回本
    // opt-in（计划 §7.4）。
    fn parallel_safe(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
        registry.load_all();

        if let Some(skill) = registry.get(&args.name) {
            // Expand the template for the model, then append a structured
            // <!--skill-acl:...--> trailer carrying the skill's allowed_tools.
            // The agent run loop scans the returned content for this trailer
            // (only `use_skill` produces it), activates the per-skill tool ACL
            // for the rest of the turn, and strips the trailer before the
            // model sees the content. Empty allowed_tools → no trailer (the
            // default no-skill-acl state means "all tools permitted" 对标参仓
            // turn/runner.rs `allowed_tools = None` semantics).
            let prompt = registry
                .resolve_async(&args.name, &args.arguments)
                .await
                .unwrap_or_default();
            if skill.allowed_tools.is_empty() {
                Ok(prompt)
            } else {
                Ok(format!(
                    "{}\n<!--skill-acl:{}-->",
                    prompt,
                    skill.allowed_tools.join(",")
                ))
            }
        } else {
            let available: Vec<String> = registry
                .list()
                .iter()
                .map(|s| format!("  {} — {}", s.name, s.description))
                .collect();
            if available.is_empty() {
                Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                    "skill '{}' not found. No skills loaded.",
                    args.name
                )))
            } else {
                Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                    "skill '{}' not found. Available:\n{}",
                    args.name,
                    available.join("\n")
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Test helper: owns a per-test temp directory and lets the test point
    /// `UseSkill::execute` (or any other code that needs to read the
    /// skill tree) at it without ever mutating the process-global `HOME`.
    ///
    /// The previous version set `HOME` for the duration of the test (a
    /// standard `ScopedHome` + `HOME_LOCK` mutex pattern), but cargo test
    /// runs N test binaries in parallel and the mutex is per-binary, so
    /// cross-binary races on the process-global `HOME` were still
    /// possible. The `core::skills::SkillRegistry` now exposes a
    /// `load_all_from(home, cwd)` that takes a caller-supplied directory;
    /// we use that and stop touching `HOME` entirely.
    struct ScopedHome {
        path: std::path::PathBuf,
    }

    impl ScopedHome {
        fn new(label: &str) -> Self {
            let mut p = std::env::temp_dir();
            p.push(format!(
                "dtcloud-skill-{}-{}-{}",
                std::process::id(),
                label,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
            ));
            std::fs::create_dir_all(&p).unwrap();
            Self { path: p }
        }
    }

    impl Drop for ScopedHome {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    async fn run_use_skill_with_home(
        home: &std::path::Path,
        args: serde_json::Value,
    ) -> std::result::Result<String, dtcloud_code_core::error::CoreError> {
        let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
        registry.load_all_from(home, std::path::Path::new("."));

        let args: super::Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        if let Some(prompt) = registry.resolve_async(&args.name, &args.arguments).await {
            Ok(prompt)
        } else {
            let available: Vec<String> = registry
                .list()
                .iter()
                .map(|s| format!("  {} — {}", s.name, s.description))
                .collect();
            if available.is_empty() {
                Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                    "skill '{}' not found. No skills loaded.",
                    args.name
                )))
            } else {
                Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                    "skill '{}' not found. Available:\n{}",
                    args.name,
                    available.join("\n")
                )))
            }
        }
    }

    #[tokio::test]
    async fn use_skill_unknown_returns_error_with_available_list() {
        let h = ScopedHome::new("unknown");
        // No user skills installed in temp home, but builtin skills are always loaded.
        let err = run_use_skill_with_home(&h.path, serde_json::json!({ "name": "no-such-skill" }))
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("not found"), "got: {msg}");
    }

    #[tokio::test]
    async fn use_skill_resolves_loaded_skill() {
        let h = ScopedHome::new("hit");
        // Create a global skill dir with a SKILL.md that has a placeholder template.
        let skill_dir = h.path.join(".dtcloud-code").join("skills").join("greet");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: greet\ndescription: Say hello\n---\nHello, $ARGUMENTS!",
        )
        .unwrap();

        let out = run_use_skill_with_home(
            &h.path,
            serde_json::json!({
                "name": "greet",
                "arguments": "world",
            }),
        )
        .await
        .unwrap();
        assert_eq!(out, "Hello, world!");
    }

    #[tokio::test]
    async fn use_skill_unknown_with_skills_lists_them() {
        let h = ScopedHome::new("list");
        let skill_dir = h.path.join(".dtcloud-code").join("skills").join("alpha");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: alpha\ndescription: First skill\n---\nunused",
        )
        .unwrap();

        let err = run_use_skill_with_home(&h.path, serde_json::json!({ "name": "beta" }))
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("alpha"), "got: {msg}");
        assert!(msg.contains("First skill"), "got: {msg}");
    }

    #[tokio::test]
    async fn use_skill_invalid_args_errors() {
        let err = UseSkill
            .execute(serde_json::json!({ "arguments": "no-name" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }

    /// Batch 7.4：并行分类钉死在工具本体——execute 纯读（扫描 skills 目录 +
    /// 模板渲染），ACL 尾注写点在 dispatch finalize（按原序串行）。防止未来
    /// 误撤回 opt-in 或误加副作用时无测试拦截（计划 §7.4 撤回条件）。
    #[test]
    fn use_skill_is_read_only_and_parallel_safe() {
        assert!(UseSkill.read_only());
        assert!(UseSkill.parallel_safe());
    }
}

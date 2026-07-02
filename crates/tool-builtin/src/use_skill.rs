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

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
        registry.load_all();

        if let Some(prompt) = registry.resolve(&args.name, &args.arguments) {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Mutex serializes use_skill tests because they mutate $HOME globally.
    static HOME_LOCK: Mutex<()> = Mutex::new(());

    struct ScopedHome {
        prev: Option<String>,
        _guard: std::sync::MutexGuard<'static, ()>,
        path: std::path::PathBuf,
    }

    impl ScopedHome {
        fn new(label: &str) -> Self {
            let guard = HOME_LOCK.lock().unwrap_or_else(|p| p.into_inner());
            let mut p = std::env::temp_dir();
            p.push(format!(
                "dtcloud-skill-{}-{}-{}-{}",
                std::process::id(),
                label,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                rand_suffix(),
            ));
            std::fs::create_dir_all(&p).unwrap();
            let prev = std::env::var("HOME").ok();
            std::env::set_var("HOME", &p);
            Self {
                prev,
                _guard: guard,
                path: p,
            }
        }
    }

    impl Drop for ScopedHome {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var("HOME", v),
                None => std::env::remove_var("HOME"),
            }
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn rand_suffix() -> u64 {
        use std::hash::{BuildHasher, Hasher, RandomState};
        let mut h = RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        );
        h.finish()
    }

    #[tokio::test]
    async fn use_skill_unknown_returns_error_with_available_list() {
        let _h = ScopedHome::new("unknown");
        // No skills installed in temp HOME.
        let err = UseSkill
            .execute(serde_json::json!({ "name": "no-such-skill" }))
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("not found") && msg.contains("No skills loaded"),
            "got: {msg}"
        );
    }

    #[tokio::test]
    async fn use_skill_resolves_loaded_skill() {
        let _h = ScopedHome::new("hit");
        // Create a global skill dir with a SKILL.md that has a placeholder template.
        let skill_dir = _h.path.join(".dtcloud-code").join("skills").join("greet");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: greet\ndescription: Say hello\n---\nHello, $ARGUMENTS!",
        )
        .unwrap();

        let out = UseSkill
            .execute(serde_json::json!({
                "name": "greet",
                "arguments": "world",
            }))
            .await
            .unwrap();
        assert_eq!(out, "Hello, world!");
    }

    #[tokio::test]
    async fn use_skill_unknown_with_skills_lists_them() {
        let _h = ScopedHome::new("list");
        let skill_dir = _h.path.join(".dtcloud-code").join("skills").join("alpha");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: alpha\ndescription: First skill\n---\nunused",
        )
        .unwrap();

        let err = UseSkill
            .execute(serde_json::json!({ "name": "beta" }))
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
}

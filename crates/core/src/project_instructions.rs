//! Project instructions: layered instruction files injected into the system prompt.
//!
//! ## Resolution (Tier 6 — multi-layer, ZCode / OpenCode / CLAUDE.md compatible)
//!
//! Instructions are loaded from up to **three layers**, merged in increasing
//! precedence so the most specific (workspace) wins on conflicts of intent,
//! though in practice they compose (later content is appended, never replaces):
//!
//! 1. **Global / user layer** — `~/.dtcloud-code/AGENTS.md`
//!    (cross-project conventions the user wants everywhere).
//! 2. **Workspace layer** — the first of these found searching upward from the
//!    current directory: `AGENTS.md` → `CLAUDE.md` → `.dtcloud-code.md`.
//!    `AGENTS.md` and `CLAUDE.md` are the de-facto standard filenames used by
//!    Codex / Cursor / Cline / ZCode / OpenCode, so we read them for migration
//!    friendliness; `.dtcloud-code.md` is the legacy dtcloud-code name.
//! 3. *(No repo-root "team" layer yet — that's the same upward search.)*
//!
//! Each layer is optional. Empty files are skipped. Duplicate exact content is
//! de-duplicated so a symlinked `CLAUDE.md` → `AGENTS.md` doesn't double-inject.
//!
//! This mirrors OpenCode `session/instruction.ts` (`globalFiles` + workspace
//! `instructionFiles`, with `CLAUDE.md` accepted when not disabled) and ZCode's
//! "user `~/.zcode/AGENTS.md` + workspace `AGENTS.md`" double layer.

use std::path::{Path, PathBuf};

/// Candidate workspace filenames, in precedence order. `AGENTS.md` and
/// `CLAUDE.md` are the ecosystem-standard names; `.dtcloud-code.md` is our
/// legacy name, kept last so a repo that has both follows the ecosystem.
const WORKSPACE_CANDIDATES: &[&str] = &["AGENTS.md", "CLAUDE.md", ".dtcloud-code.md"];

/// Load the **global / user** instructions from `~/.dtcloud-code/AGENTS.md`.
///
/// Returns `None` if `$HOME` is unset, the file is absent, or it is empty.
#[must_use]
pub fn load_global_instructions() -> Option<String> {
    let home = std::env::var_os("HOME")?;
    let path = Path::new(&home).join(".dtcloud-code").join("AGENTS.md");
    read_nonempty(&path)
}

/// Load the **workspace** instructions: the first existing non-empty file among
/// `AGENTS.md`, `CLAUDE.md`, `.dtcloud-code.md`, searching from the current
/// directory upward to the filesystem root.
///
/// Only the first match is used (precedence), so a repo with both
/// `AGENTS.md` and `.dtcloud-code.md` injects only the `AGENTS.md` content —
/// this matches OpenCode's `instructionFiles` behaviour and avoids conflicting
/// duplicated guidance.
#[must_use]
pub fn load_workspace_instructions() -> Option<String> {
    let mut dir = std::env::current_dir().ok()?;
    loop {
        for name in WORKSPACE_CANDIDATES {
            let path = dir.join(name);
            if let Some(content) = read_nonempty(&path) {
                return Some(content);
            }
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

/// Back-compat shim: the previous single-file loader. Now returns the
/// workspace layer only (callers that also want the global layer should use
/// [`load_project_instructions`] or [`build_system_prompt`]).
#[must_use]
pub fn load_project_instructions() -> Option<String> {
    load_workspace_instructions()
}

/// Read a file, returning `Some(content)` only if it exists and is non-empty
/// after trimming. Keeps empty/whitespace-only files from polluting the prompt.
fn read_nonempty(path: &Path) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    let trimmed = content.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(content)
    }
}

/// All workspace-layer candidates that exist (for diagnostics / `/context`).
/// Returns absolute paths in upward-search order. Empty if none exist.
#[must_use]
pub fn existing_workspace_files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(mut dir) = std::env::current_dir() {
        loop {
            for name in WORKSPACE_CANDIDATES {
                let path = dir.join(name);
                if path.is_file() {
                    out.push(path);
                }
            }
            if !dir.pop() {
                break;
            }
        }
    }
    out
}

/// Load the enterprise AI rules from `~/.dtcloud-code/company-ai-rules/`.
pub fn load_company_ai_rules() -> Option<String> {
    let base = crate::dtcloud::company_ai_rules_path();
    let candidates = ["AGENTS.md", "CLAUDE.md", "README.md", "RULES.md"];
    for name in &candidates {
        let path = base.join(name);
        if let Some(content) = read_nonempty(&path) {
            return Some(content);
        }
    }
    None
}

/// Build a system prompt that includes the merged global + workspace
/// instruction layers.
///
/// Layering (global injected first, enterprise AI rules second, workspace
/// last — workspace is "most specific" and reads last, matching OpenCode's
/// append-then-the-model-sees-latest ordering). Exact-duplicate bodies are
/// collapsed so a `CLAUDE.md` symlinked to `AGENTS.md` injects once.
#[must_use]
pub fn build_system_prompt(base_prompt: &str) -> String {
    let mut prompt = base_prompt.to_string();
    let mut seen: Vec<String> = Vec::new();

    // Global first (broadest, user-wide conventions).
    if let Some(global) = load_global_instructions() {
        if !seen.contains(&global) {
            prompt.push_str("\n\n## Global Instructions (~/");
            prompt.push_str(".dtcloud-code/AGENTS.md)\n\n");
            prompt.push_str(&global);
            seen.push(global);
        }
    }
    // Enterprise AI rules second (DTCloud-specific coding conventions).
    if let Some(ai_rules) = load_company_ai_rules() {
        if !seen.contains(&ai_rules) {
            prompt.push_str("\n\n## Enterprise AI Development Rules\n\n");
            prompt.push_str(&ai_rules);
            seen.push(ai_rules);
        }
    }
    // Workspace last (most specific — project/repo conventions).
    if let Some(workspace) = load_workspace_instructions() {
        if !seen.contains(&workspace) {
            prompt.push_str("\n\n## Project Instructions\n\n");
            prompt.push_str(&workspace);
            seen.push(workspace);
        }
    }

    prompt
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::Mutex;

    // Serialize tests that mutate cwd/HOME so they don't race each other.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    /// A scoped cwd + HOME override. Restores both on drop. Used because the
    // instruction loaders read `std::env::current_dir()` and `$HOME`.
    struct ScopedCwd {
        prev_cwd: Option<PathBuf>,
        prev_home: Option<std::ffi::OsString>,
        // Held until drop so concurrent tests serialize on ENV_LOCK.
        _env_lock: std::sync::MutexGuard<'static, ()>,
    }
    impl ScopedCwd {
        fn enter(cwd: &Path, home: &Path) -> Self {
            // SAFETY: ENV_LOCK is a process-lifetime static; we leak a 'static
            // handle to its guard so it can outlive this fn frame and be stored
            // on the struct (released in Drop). Tests run single-process.
            let guard: std::sync::MutexGuard<'static, ()> =
                ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let prev_cwd = std::env::current_dir().ok();
            let prev_home = std::env::var_os("HOME");
            std::env::set_current_dir(cwd).unwrap();
            std::env::set_var("HOME", home);
            Self {
                prev_cwd,
                prev_home,
                _env_lock: guard,
            }
        }
    }
    impl Drop for ScopedCwd {
        fn drop(&mut self) {
            if let Some(c) = &self.prev_cwd {
                let _ = std::env::set_current_dir(c);
            }
            match &self.prev_home {
                Some(h) => std::env::set_var("HOME", h),
                None => std::env::remove_var("HOME"),
            }
        }
    }

    fn write(path: &Path, body: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, body).unwrap();
    }

    #[test]
    fn workspace_prefers_agents_md_over_claude_and_legacy() {
        let tmp = std::env::temp_dir().join("dtcloud_pi_agents");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let home = std::env::temp_dir().join("dtcloud_pi_agents_home");
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        write(&tmp.join("AGENTS.md"), "use AGENTS");
        write(&tmp.join("CLAUDE.md"), "use CLAUDE");
        write(&tmp.join(".dtcloud-code.md"), "use LEGACY");

        let _g = ScopedCwd::enter(&tmp, &home);
        let got = load_workspace_instructions().expect("should find a file");
        assert!(got.contains("use AGENTS"), "AGENTS.md must win, got: {got}");
        assert!(!got.contains("CLAUDE"));
        assert!(!got.contains("LEGACY"));
    }

    #[test]
    fn workspace_falls_back_to_claude_md() {
        let tmp = std::env::temp_dir().join("dtcloud_pi_claude");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let home = std::env::temp_dir().join("dtcloud_pi_claude_home");
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        write(&tmp.join("CLAUDE.md"), "use CLAUDE");
        write(&tmp.join(".dtcloud-code.md"), "use LEGACY");

        let _g = ScopedCwd::enter(&tmp, &home);
        let got = load_workspace_instructions().expect("should find CLAUDE.md");
        assert!(
            got.contains("use CLAUDE"),
            "CLAUDE.md is next in precedence, got: {got}"
        );
        assert!(!got.contains("LEGACY"));
    }

    #[test]
    fn workspace_searches_upward() {
        let root = std::env::temp_dir().join("dtcloud_pi_up");
        let _ = fs::remove_dir_all(&root);
        let home = std::env::temp_dir().join("dtcloud_pi_up_home");
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        // AGENTS.md at the root; cwd is a subdir.
        write(&root.join("AGENTS.md"), "parent instructions");
        let nested = root.join("a/b/c");
        fs::create_dir_all(&nested).unwrap();

        let _g = ScopedCwd::enter(&nested, &home);
        let got = load_workspace_instructions().expect("should find parent AGENTS.md");
        assert!(got.contains("parent instructions"));
    }

    #[test]
    fn global_loaded_from_home_dtcloud_code() {
        let tmp = std::env::temp_dir().join("dtcloud_pi_global");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let home = std::env::temp_dir().join("dtcloud_pi_global_home");
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        write(
            &home.join(".dtcloud-code").join("AGENTS.md"),
            "global rules",
        );

        let _g = ScopedCwd::enter(&tmp, &home);
        let got = load_global_instructions().expect("should load global");
        assert!(got.contains("global rules"));
    }

    #[test]
    fn build_system_prompt_merges_global_then_workspace() {
        let tmp = std::env::temp_dir().join("dtcloud_pi_merge");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let home = std::env::temp_dir().join("dtcloud_pi_merge_home");
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        write(&home.join(".dtcloud-code").join("AGENTS.md"), "GLOBAL");
        write(&tmp.join("AGENTS.md"), "WORKSPACE");

        let _g = ScopedCwd::enter(&tmp, &home);
        let prompt = build_system_prompt("BASE");
        // Order: global section before workspace section.
        let g_pos = prompt.find("GLOBAL").unwrap();
        let w_pos = prompt.find("WORKSPACE").unwrap();
        assert!(g_pos < w_pos, "global must precede workspace");
        assert!(prompt.starts_with("BASE"));
    }

    #[test]
    fn build_system_prompt_dedupes_identical_layers() {
        // If global and workspace have identical content, inject only once.
        let tmp = std::env::temp_dir().join("dtcloud_pi_dedup");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let home = std::env::temp_dir().join("dtcloud_pi_dedup_home");
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        let body = "same content both places";
        write(&home.join(".dtcloud-code").join("AGENTS.md"), body);
        write(&tmp.join("AGENTS.md"), body);

        let _g = ScopedCwd::enter(&tmp, &home);
        let prompt = build_system_prompt("BASE");
        let count = prompt.matches(body).count();
        assert_eq!(count, 1, "duplicate body should inject once, got {count}");
    }

    #[test]
    fn empty_files_are_skipped() {
        let tmp = std::env::temp_dir().join("dtcloud_pi_empty");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let home = std::env::temp_dir().join("dtcloud_pi_empty_home");
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        write(&tmp.join("AGENTS.md"), "   \n\n  "); // whitespace only

        let _g = ScopedCwd::enter(&tmp, &home);
        assert!(load_workspace_instructions().is_none());
        // build_system_prompt should still produce just the base.
        let prompt = build_system_prompt("BASE");
        assert_eq!(prompt, "BASE");
    }

    #[test]
    fn no_files_yields_just_base_prompt() {
        let tmp = std::env::temp_dir().join("dtcloud_pi_none");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let home = std::env::temp_dir().join("dtcloud_pi_none_home");
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();

        let _g = ScopedCwd::enter(&tmp, &home);
        assert_eq!(build_system_prompt("BASE"), "BASE");
    }
}

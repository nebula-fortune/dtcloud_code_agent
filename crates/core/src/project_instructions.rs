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
    load_global_instructions_from(Path::new(&home))
}

/// Path-injected core of [`load_global_instructions`] — tests point it at
/// a `TempDir` instead of mutating the process-global `$HOME`.
fn load_global_instructions_from(home: &Path) -> Option<String> {
    read_nonempty(&home.join(".dtcloud-code").join("AGENTS.md"))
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
    load_workspace_instructions_from(&std::env::current_dir().ok()?)
}

/// Path-injected core of [`load_workspace_instructions`]: the upward search
/// starting from `start` instead of the process-global cwd (which tests
/// must never mutate — `set_current_dir` races every parallel test).
fn load_workspace_instructions_from(start: &Path) -> Option<String> {
    let mut dir = start.to_path_buf();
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
    build_system_prompt_from(
        base_prompt,
        load_global_instructions(),
        load_company_ai_rules(),
        load_workspace_instructions(),
    )
}

/// Merge logic of [`build_system_prompt`] with the three layers injected —
/// tests exercise ordering / de-duplication without touching `$HOME` or
/// the process-global cwd.
fn build_system_prompt_from(
    base_prompt: &str,
    global: Option<String>,
    ai_rules: Option<String>,
    workspace: Option<String>,
) -> String {
    let mut prompt = base_prompt.to_string();
    let mut seen: Vec<String> = Vec::new();

    // Global first (broadest, user-wide conventions).
    if let Some(global) = global {
        if !seen.contains(&global) {
            prompt.push_str("\n\n## Global Instructions (~/");
            prompt.push_str(".dtcloud-code/AGENTS.md)\n\n");
            prompt.push_str(&global);
            seen.push(global);
        }
    }
    // Enterprise AI rules second (DTCloud-specific coding conventions).
    if let Some(ai_rules) = ai_rules {
        if !seen.contains(&ai_rules) {
            prompt.push_str("\n\n## Enterprise AI Development Rules\n\n");
            prompt.push_str(&ai_rules);
            seen.push(ai_rules);
        }
    }
    // Workspace last (most specific — project/repo conventions).
    if let Some(workspace) = workspace {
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
    use tempfile::TempDir;

    // All loaders are exercised through their path-injected `*_from`
    // variants with per-test `TempDir`s. The previous suite flipped the
    // process-global cwd and `$HOME` (via `ScopedCwd`), which raced every
    // other parallel test that resolves paths through cwd/HOME — a
    // recurring source of random CI failures. No env/cwd mutation here.

    fn write(path: &Path, body: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, body).unwrap();
    }

    #[test]
    fn workspace_prefers_agents_md_over_claude_and_legacy() {
        let tmp = TempDir::new().unwrap();
        write(&tmp.path().join("AGENTS.md"), "use AGENTS");
        write(&tmp.path().join("CLAUDE.md"), "use CLAUDE");
        write(&tmp.path().join(".dtcloud-code.md"), "use LEGACY");

        let got = load_workspace_instructions_from(tmp.path()).expect("should find a file");
        assert!(got.contains("use AGENTS"), "AGENTS.md must win, got: {got}");
        assert!(!got.contains("CLAUDE"));
        assert!(!got.contains("LEGACY"));
    }

    #[test]
    fn workspace_falls_back_to_claude_md() {
        let tmp = TempDir::new().unwrap();
        write(&tmp.path().join("CLAUDE.md"), "use CLAUDE");
        write(&tmp.path().join(".dtcloud-code.md"), "use LEGACY");

        let got = load_workspace_instructions_from(tmp.path()).expect("should find CLAUDE.md");
        assert!(
            got.contains("use CLAUDE"),
            "CLAUDE.md is next in precedence, got: {got}"
        );
        assert!(!got.contains("LEGACY"));
    }

    #[test]
    fn workspace_searches_upward() {
        let root = TempDir::new().unwrap();
        // AGENTS.md at the root; the search starts in a nested subdir.
        write(&root.path().join("AGENTS.md"), "parent instructions");
        let nested = root.path().join("a/b/c");
        fs::create_dir_all(&nested).unwrap();

        let got = load_workspace_instructions_from(&nested).expect("should find parent AGENTS.md");
        assert!(got.contains("parent instructions"));
    }

    #[test]
    fn global_loaded_from_home_dtcloud_code() {
        let home = TempDir::new().unwrap();
        write(
            &home.path().join(".dtcloud-code").join("AGENTS.md"),
            "global rules",
        );

        let got = load_global_instructions_from(home.path()).expect("should load global");
        assert!(got.contains("global rules"));
    }

    #[test]
    fn build_system_prompt_merges_global_then_workspace() {
        let prompt = build_system_prompt_from(
            "BASE",
            Some("GLOBAL".to_string()),
            None,
            Some("WORKSPACE".to_string()),
        );
        // Order: global section before workspace section.
        let g_pos = prompt.find("GLOBAL").unwrap();
        let w_pos = prompt.find("WORKSPACE").unwrap();
        assert!(g_pos < w_pos, "global must precede workspace");
        assert!(prompt.starts_with("BASE"));
    }

    #[test]
    fn build_system_prompt_includes_enterprise_rules_between_layers() {
        let prompt = build_system_prompt_from(
            "BASE",
            Some("GLOBAL".to_string()),
            Some("RULES".to_string()),
            Some("WORKSPACE".to_string()),
        );
        let g_pos = prompt.find("GLOBAL").unwrap();
        let r_pos = prompt.find("RULES").unwrap();
        let w_pos = prompt.find("WORKSPACE").unwrap();
        assert!(
            g_pos < r_pos && r_pos < w_pos,
            "order must be global < enterprise rules < workspace"
        );
    }

    #[test]
    fn build_system_prompt_dedupes_identical_layers() {
        // If global and workspace have identical content, inject only once.
        let body = "same content both places".to_string();
        let prompt =
            build_system_prompt_from("BASE", Some(body.clone()), None, Some(body.clone()));
        let count = prompt.matches(&body).count();
        assert_eq!(count, 1, "duplicate body should inject once, got {count}");
    }

    #[test]
    fn empty_files_are_skipped() {
        let tmp = TempDir::new().unwrap();
        write(&tmp.path().join("AGENTS.md"), "   \n\n  "); // whitespace only

        // The whitespace-only file must be skipped. NOTE: the upward
        // search continues past the TempDir into /tmp and / — on any
        // normal machine those contain no AGENTS.md; if one ever appears
        // there this assertion (not the code) needs a hermetic root.
        assert!(load_workspace_instructions_from(tmp.path()).is_none());
        // build_system_prompt should still produce just the base.
        let prompt = build_system_prompt_from("BASE", None, None, None);
        assert_eq!(prompt, "BASE");
    }

    #[test]
    fn no_files_yields_just_base_prompt() {
        assert_eq!(build_system_prompt_from("BASE", None, None, None), "BASE");
    }
}

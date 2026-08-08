//! Plugin installation: `git clone` a plugin repo into `~/.dtcloud-code/plugins/`
//! and surface its skills/commands/MCP server config to the agent.
//!
//! A plugin repo may contain any subset of:
//! - `SKILL.md` / `.dtcloud-code/skills/<name>/SKILL.md` — copied into `~/.dtcloud-code/skills/`
//! - `.dtcloud-code/commands/*.md`                     — copied into `~/.dtcloud-code/commands/`
//! - `plugin.toml` with `[[plugins]]` MCP entries  — returned for the caller to merge
//!   into the active config (the caller owns the toml round-trip).
//!
//! Layout after install:
//! ```text
//! ~/.dtcloud-code/plugins/<name>/        ← the cloned repo
//! ~/.dtcloud-code/skills/<name>/         ← skills surfaced (namespaced under the plugin)
//! ~/.dtcloud-code/commands/<name>/*.md   ← commands surfaced
//! ```

use std::path::{Path, PathBuf};

/// Outcome of a plugin install.
#[derive(Debug, Clone)]
pub struct InstallOutcome {
    /// Plugin name (repo basename, sanitized).
    pub name: String,
    /// Where the repo was cloned to.
    pub clone_path: PathBuf,
    /// Skills surfaced (count + names).
    pub skills: Vec<String>,
    /// Commands surfaced (count + names).
    pub commands: Vec<String>,
    /// MCP server entries parsed from `plugin.toml` (raw toml fragment text
    /// per `[[plugins]]` block, for the caller to splice into the active
    /// config). Empty if the plugin declares no MCP servers.
    pub plugin_toml: Option<String>,
}

impl InstallOutcome {
    fn report(&self) {
        eprintln!("\n\x1b[32m✓ Installed plugin '{}'\x1b[0m", self.name);
        eprintln!("  path: {}", self.clone_path.display());
        if !self.skills.is_empty() {
            eprintln!(
                "  skills ({}): {}",
                self.skills.len(),
                self.skills.join(", ")
            );
        }
        if !self.commands.is_empty() {
            eprintln!(
                "  commands ({}): {}",
                self.commands.len(),
                self.commands.join(", ")
            );
        }
        if self.plugin_toml.is_some() {
            eprintln!("  MCP servers: declared in plugin.toml (merge pending)");
        }
        if self.skills.is_empty() && self.commands.is_empty() && self.plugin_toml.is_none() {
            eprintln!(
                "  \x1b[33m(no skills/commands/MCP config found — plugin may be empty)\x1b[0m"
            );
        }
    }
}

/// Errors surfaced from plugin install.
#[derive(Debug)]
pub enum InstallError {
    /// `git` binary not found on PATH.
    GitNotFound,
    /// `git clone` failed (stderr included).
    CloneFailed(String),
    /// ~/.dtcloud-code unreachable (HOME unset / dir creation failed).
    HomeUnavailable(String),
    /// A plugin with this name is already installed.
    AlreadyInstalled(String),
    /// Invalid repo URL (couldn't derive a name).
    InvalidRepoUrl,
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::GitNotFound => write!(f, "git binary not found on PATH"),
            InstallError::CloneFailed(s) => write!(f, "git clone failed: {s}"),
            InstallError::HomeUnavailable(s) => write!(f, "home dir unavailable: {s}"),
            InstallError::AlreadyInstalled(n) => {
                write!(
                    f,
                    "plugin '{n}' already installed (use `/plugin remove {n}` first)"
                )
            }
            InstallError::InvalidRepoUrl => {
                write!(f, "could not derive a plugin name from the URL")
            }
        }
    }
}

impl std::error::Error for InstallError {}

/// Root of the per-user dtcloud-code data dir (`~/.dtcloud-code`), created if missing.
fn dtcloud_code_home() -> Result<PathBuf, InstallError> {
    let home = std::env::var("HOME")
        .map_err(|_| InstallError::HomeUnavailable("$HOME is not set".to_string()))?;
    let dir = PathBuf::from(home).join(".dtcloud-code");
    std::fs::create_dir_all(&dir).map_err(|e| {
        InstallError::HomeUnavailable(format!("create {} failed: {}", dir.display(), e))
    })?;
    Ok(dir)
}

/// Derive a plugin name from a git URL: last path segment, strip `.git`.
#[must_use]
pub fn plugin_name_from_url(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches('/');
    let last = trimmed.rsplit(['/', ':']).next()?;
    let name = last.trim_end_matches(".git");
    if name.is_empty() || name.contains('/') {
        return None;
    }
    // Sanitize: keep alnum, dash, underscore, dot.
    let sanitized: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() {
        None
    } else {
        Some(sanitized)
    }
}

/// Install a plugin from a git URL.
pub fn install(repo_url: &str) -> Result<InstallOutcome, InstallError> {
    // Fail fast if git isn't on PATH.
    which_git().ok_or(InstallError::GitNotFound)?;

    let name = plugin_name_from_url(repo_url).ok_or(InstallError::InvalidRepoUrl)?;
    let home = dtcloud_code_home()?;
    let plugins_dir = home.join("plugins");
    std::fs::create_dir_all(&plugins_dir).map_err(|e| {
        InstallError::HomeUnavailable(format!("create {} failed: {}", plugins_dir.display(), e))
    })?;
    let clone_path = plugins_dir.join(&name);
    if clone_path.exists() {
        return Err(InstallError::AlreadyInstalled(name));
    }

    // Clone (shallow, depth 1, quiet).
    let clone_out = std::process::Command::new("git")
        .args(["clone", "--depth", "1", "--quiet", repo_url])
        .arg(&clone_path)
        .output()
        .map_err(|e| InstallError::CloneFailed(format!("spawn git: {e}")))?;
    if !clone_out.status.success() {
        let stderr = String::from_utf8_lossy(&clone_out.stderr)
            .trim()
            .to_string();
        // Clean up partial clone if any.
        let _ = std::fs::remove_dir_all(&clone_path);
        return Err(InstallError::CloneFailed(stderr));
    }

    // Surface skills + commands; collect MCP config.
    let skills = surface_skills(&home, &name, &clone_path);
    let commands = surface_commands(&home, &name, &clone_path);
    let plugin_toml = read_plugin_toml(&clone_path);

    let outcome = InstallOutcome {
        name,
        clone_path,
        skills,
        commands,
        plugin_toml,
    };
    outcome.report();
    Ok(outcome)
}

/// List installed plugins (names + whether each has skills/commands/MCP).
pub fn list_installed() -> Result<Vec<(String, PathBuf)>, InstallError> {
    let home = dtcloud_code_home()?;
    let plugins_dir = home.join("plugins");
    if !plugins_dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&plugins_dir).map_err(|e| {
        InstallError::HomeUnavailable(format!("read {}: {}", plugins_dir.display(), e))
    })? {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        let path = entry.path();
        if path.is_dir() {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if !name.is_empty() {
                out.push((name, path));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Remove an installed plugin: delete its clone AND the surfaced skills/commands
/// namespaced under it. Returns false if no such plugin was installed.
pub fn remove(name: &str) -> Result<bool, InstallError> {
    // Sanitize the name to prevent path traversal.
    let sanitized = plugin_name_from_url(name).ok_or(InstallError::InvalidRepoUrl)?;
    let home = dtcloud_code_home()?;
    let clone_path = home.join("plugins").join(&sanitized);
    if !clone_path.exists() {
        return Ok(false);
    }
    // Remove the clone.
    std::fs::remove_dir_all(&clone_path).map_err(|e| {
        InstallError::HomeUnavailable(format!("remove {}: {}", clone_path.display(), e))
    })?;
    // Remove surfaced skills/commands (best-effort).
    let _ = std::fs::remove_dir_all(home.join("skills").join(&sanitized));
    let _ = std::fs::remove_dir_all(home.join("commands").join(&sanitized));
    eprintln!("\x1b[32m✓ Removed plugin '{sanitized}'\x1b[0m");
    Ok(true)
}

/// Surface skills from the cloned repo into ~/.dtcloud-code/skills/<plugin>/.
/// Recognized layouts:
/// - repo/SKILL.md
/// - repo/.dtcloud-code/skills/<name>/SKILL.md
/// - repo/skills/<name>/SKILL.md
fn surface_skills(home: &Path, plugin_name: &str, clone_root: &Path) -> Vec<String> {
    let dest_root = home.join("skills").join(plugin_name);
    let mut surfaced = Vec::new();

    // Case 1: a single SKILL.md at repo root → becomes <plugin>/SKILL.md.
    let root_skill = clone_root.join("SKILL.md");
    if root_skill.is_file() {
        let _ = std::fs::create_dir_all(&dest_root);
        if std::fs::copy(&root_skill, dest_root.join("SKILL.md")).is_ok() {
            surfaced.push(plugin_name.to_string());
        }
    }

    // Case 2 & 3: scan a skills directory for <name>/SKILL.md.
    for skills_dir in [
        clone_root.join(".dtcloud-code").join("skills"),
        clone_root.join("skills"),
    ] {
        if !skills_dir.is_dir() {
            continue;
        }
        if let Ok(entries) = std::fs::read_dir(&skills_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let skill_file = if path.is_dir() {
                    path.join("SKILL.md")
                } else {
                    // A bare .md file directly under skills/.
                    path.clone()
                };
                if !skill_file.is_file() {
                    continue;
                }
                let skill_name = skill_file
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .unwrap_or(plugin_name)
                    .to_string();
                let dest = dest_root.join(&skill_name);
                let _ = std::fs::create_dir_all(&dest);
                if std::fs::copy(&skill_file, dest.join("SKILL.md")).is_ok() {
                    surfaced.push(format!("{plugin_name}/{skill_name}"));
                }
            }
        }
    }

    surfaced.sort();
    surfaced.dedup();
    surfaced
}

/// Surface slash commands from the cloned repo into ~/.dtcloud-code/commands/<plugin>/.
/// Recognized layouts:
/// - repo/.dtcloud-code/commands/*.md
/// - repo/commands/*.md
fn surface_commands(home: &Path, plugin_name: &str, clone_root: &Path) -> Vec<String> {
    let dest = home.join("commands").join(plugin_name);
    let mut surfaced = Vec::new();

    for commands_dir in [
        clone_root.join(".dtcloud-code").join("commands"),
        clone_root.join("commands"),
    ] {
        if !commands_dir.is_dir() {
            continue;
        }
        if let Ok(entries) = std::fs::read_dir(&commands_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| !e.eq_ignore_ascii_case("md"))
                {
                    continue;
                }
                let cmd_name = path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                if cmd_name.is_empty() {
                    continue;
                }
                let _ = std::fs::create_dir_all(&dest);
                if std::fs::copy(&path, dest.join(format!("{cmd_name}.md"))).is_ok() {
                    surfaced.push(cmd_name);
                }
            }
        }
    }

    surfaced.sort();
    surfaced.dedup();
    surfaced
}

/// Read the plugin's `plugin.toml` (raw text) for the caller to splice its
/// `[[plugins]]` MCP entries into the active config.
fn read_plugin_toml(clone_root: &Path) -> Option<String> {
    let path = clone_root.join("plugin.toml");
    if path.is_file() {
        std::fs::read_to_string(&path).ok()
    } else {
        None
    }
}

/// Locate the `git` binary on PATH (no external dep).
fn which_git() -> Option<PathBuf> {
    which_git_in(&std::env::var_os("PATH")?)
}

/// Pure core of [`which_git`]: search an explicit PATH value. Split out
/// so tests can cover the miss path without removing the process-global
/// `PATH` — that mutation raced every other parallel test that spawns a
/// subprocess (git/sh/ssh...), a recurring source of random CI failures.
fn which_git_in(path_env: &std::ffi::OsStr) -> Option<PathBuf> {
    for dir in std::env::split_paths(path_env) {
        let candidate = dir.join("git");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_from_url_handles_common_shapes() {
        assert_eq!(
            plugin_name_from_url("https://github.com/foo/bar.git"),
            Some("bar".into())
        );
        assert_eq!(
            plugin_name_from_url("git@github.com:foo/bar"),
            Some("bar".into())
        );
        assert_eq!(
            plugin_name_from_url("https://atomgit.com/a/b/c.git"),
            Some("c".into())
        );
        assert_eq!(
            plugin_name_from_url("ssh://git@host/x/y.git/"),
            Some("y".into())
        );
        // Sanitization: spaces/special chars become underscores.
        assert_eq!(
            plugin_name_from_url("https://h/o/weird name.git"),
            Some("weird_name".into())
        );
        // Empty / no slash → None.
        assert_eq!(plugin_name_from_url(""), None);
        assert_eq!(plugin_name_from_url("   "), None);
    }

    #[test]
    fn which_git_misses_on_bogus_path() {
        // No process-global PATH mutation — the value under test is passed
        // explicitly. Covers the lookup half of `install`'s fail-fast
        // guard (`which_git().ok_or(InstallError::GitNotFound)?`); the
        // error mapping itself is a one-line `ok_or`.
        let bogus = std::ffi::OsStr::new("/definitely/not/a/real/dir:/also/not/real");
        assert!(which_git_in(bogus).is_none());
        // Empty PATH → no candidates → None.
        assert!(which_git_in(std::ffi::OsStr::new("")).is_none());
        // Sanity: on a dev/CI host with git installed, the real PATH
        // resolves to an existing file.
        if let Some(path) = std::env::var_os("PATH") {
            if let Some(git) = which_git_in(&path) {
                assert!(git.is_file());
            }
        }
    }
}
